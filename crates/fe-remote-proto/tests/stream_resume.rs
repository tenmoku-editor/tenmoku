//! Resumable streams (D § 7): offset-numbered chunks, credit that
//! acknowledges, the capped resend buffer, and the resume exchange, tested
//! by cutting the link at a frame boundary and inside a frame.

use fe_remote_proto::testing::{self, Cut, Direction, Latency, RawPeer};
use fe_remote_proto::window::{INITIAL_WINDOW, MIN_WINDOW};
use fe_remote_proto::{
    Accept, BUILD, Chunk, Config, Credit, Event, FsOp, HEADER, Hello, IoKind, Kind, Link, Lost,
    Mux, MuxError, PROTOCOL, PathBytes, ResumableStream, Resume, ResumeHandle, SessionToken,
    Status, StreamEvent, StreamOffset, StreamResume, Welcome, body, chan, encode, encoded_len,
};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

const CHAN: u16 = chan::FIRST_DYNAMIC;
const TOKEN: SessionToken = SessionToken([5; 16]);
/// Each chunk the tests send.
const LEN: usize = 1000;

fn quiet() -> Config {
    Config {
        heartbeat: None,
        ..Config::default()
    }
}

/// Chunk `i`'s bytes: no two chunks alike, so a duplicate or a missing one
/// shows.
fn payload(i: usize) -> Vec<u8> {
    (0..LEN).map(|j| ((i * 7 + j) % 251) as u8).collect()
}

fn all(range: std::ops::Range<usize>) -> Vec<u8> {
    range.flat_map(payload).collect()
}

/// The wire length of chunk `i`'s frame.
fn frame_len(i: usize) -> u64 {
    let chunk = Chunk {
        offset: (i * LEN) as u64,
        bytes: payload(i),
    };
    (HEADER + encoded_len(&chunk).unwrap()) as u64
}

fn hello_len() -> u64 {
    let hello = Hello {
        protocol: PROTOCOL,
        build: BUILD.into(),
        window: quiet().window,
        resume: None,
        location: testing::location(),
        reconnect_grace: None,
    };
    encode(Kind::Hello, chan::CONTROL, 0, &hello).unwrap().len() as u64
}

fn welcome_len() -> u64 {
    let welcome = Welcome {
        protocol: PROTOCOL,
        build: BUILD.into(),
        window: quiet().window,
        session: TOKEN,
        streams: Vec::new(),
    };
    encode(Kind::Welcome, chan::CONTROL, 0, &welcome)
        .unwrap()
        .len() as u64
}

/// Handshakes a client on `ours` with a server on `theirs`. The server
/// answers each of `Hello.resume`'s streams with `answer`, and takes its
/// stream up with what the client said, as a server resuming does.
fn connect(
    ours: Link,
    theirs: Link,
    resume: Option<Resume>,
    server_stream: Option<ResumeHandle>,
) -> (Mux, Welcome, Mux) {
    let server = thread::spawn(move || {
        let mut asked = Vec::new();
        let (mux, _) = Mux::server(theirs, quiet(), |hello| {
            let mut streams = Vec::new();
            for offset in hello.resume.iter().flat_map(|r| &r.streams) {
                let handle = server_stream.as_ref().expect("a stream to resume");
                streams.push(handle.answer(offset.recv_next).map_err(|e| e.to_string())?);
                asked.push(StreamResume::From(*offset));
            }
            Ok(Accept {
                session: TOKEN,
                streams,
            })
        })
        .unwrap();
        (mux, asked, server_stream)
    });
    let (client, welcome) = Mux::client(ours, quiet(), testing::location(), resume).unwrap();
    let (server, asked, server_stream) = server.join().unwrap();
    for peer in asked {
        server
            .resume(server_stream.as_ref().unwrap(), peer)
            .unwrap();
    }
    (client, welcome, server)
}

/// A client and a server whose link is cut by `cut` on the client's end,
/// each with the resumable stream on [`CHAN`].
fn cut_pair(cut: Cut, cap: usize) -> (Mux, ResumableStream, Mux, ResumableStream) {
    let (ours, theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let c = client.resumable(CHAN, cap).unwrap();
    let s = server.resumable(CHAN, cap).unwrap();
    (client, c, server, s)
}

/// Reconnects over a fresh link: the client's `Hello.resume` names its
/// stream's `recv_next`, the server answers with its own, and each takes
/// its stream up. Returns the `Welcome`'s entry.
fn reconnect(client: &ResumeHandle, server: &ResumeHandle) -> (Mux, Mux, StreamResume) {
    let (ours, theirs) = Link::pipe().unwrap();
    let resume = Resume {
        session: TOKEN,
        streams: vec![client.offset()],
    };
    let (c, welcome, s) = connect(ours, theirs, Some(resume), Some(server.clone()));
    let [answer] = welcome.streams[..] else {
        panic!("{:?}", welcome.streams);
    };
    c.resume(client, answer).unwrap();
    (c, s, answer)
}

/// Reads `stream` to its `End`.
fn read_to_end(stream: &mut ResumableStream) -> (Vec<StreamEvent>, Status) {
    let mut events = Vec::new();
    loop {
        match stream.recv().expect("an End first") {
            StreamEvent::End(status) => return (events, status),
            ev => events.push(ev),
        }
    }
}

fn data(events: &[StreamEvent]) -> Vec<u8> {
    events
        .iter()
        .flat_map(|ev| match ev {
            StreamEvent::Data(bytes) => bytes.clone(),
            ev => panic!("not data: {ev:?}"),
        })
        .collect()
}

/// Sends chunks `0..12` from one side to the other, cutting the link
/// after chunk 5's frame (or halfway through chunk 6's): chunks 0 to 7
/// go before the cut is seen, and 8 to 11 while the link is down. After
/// the resume every byte arrives once.
fn cut_and_resume(from_client: bool, inside_frame: bool) {
    let before: u64 = (0..6).map(frame_len).sum();
    let mid = if inside_frame { frame_len(6) / 2 } else { 0 };
    let cut = if from_client {
        Cut {
            direction: Direction::Out,
            at: hello_len() + before + mid,
        }
    } else {
        Cut {
            direction: Direction::In,
            at: welcome_len() + before + mid,
        }
    };
    let (client, c, server, s) = cut_pair(cut, 1 << 20);
    let (sender, mut receiver) = if from_client { (c, s) } else { (s, c) };
    for i in 0..8 {
        sender.send_bytes(&payload(i)).unwrap();
    }
    client.wait_lost();
    server.wait_lost();
    // Only whole frames were delivered: a frame cut short is dropped.
    let mut got = Vec::new();
    for _ in 0..6 {
        let Some(StreamEvent::Data(bytes)) = receiver.recv() else {
            panic!("chunk missing");
        };
        got.extend(bytes);
    }
    assert_eq!(got, all(0..6));
    assert_eq!(receiver.handle().recv_next(), 6 * LEN as u64);
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(receiver.poll_recv(&mut cx), Poll::Pending);
    for i in 8..12 {
        sender.send_bytes(&payload(i)).unwrap();
    }
    sender.end(Status::Ok).unwrap();

    let (ch, sh) = if from_client {
        (sender.handle(), receiver.handle())
    } else {
        (receiver.handle(), sender.handle())
    };
    let (_client, _server, answer) = reconnect(&ch, &sh);
    let expect_server_next = if from_client { 6 * LEN as u64 } else { 0 };
    assert_eq!(
        answer,
        StreamResume::From(fe_remote_proto::StreamOffset {
            chan: CHAN,
            recv_next: expect_server_next
        })
    );
    let (events, status) = read_to_end(&mut receiver);
    assert_eq!(status, Status::Ok);
    assert_eq!(events.len(), 6, "one event per chunk, none twice");
    got.extend(data(&events));
    assert_eq!(got, all(0..12));
}

#[test]
fn client_to_server_cut_at_a_frame_boundary_resumes_exactly() {
    let _watchdog = testing::watchdog();
    cut_and_resume(true, false);
}

#[test]
fn client_to_server_cut_inside_a_frame_resumes_exactly() {
    let _watchdog = testing::watchdog();
    cut_and_resume(true, true);
}

#[test]
fn server_to_client_cut_at_a_frame_boundary_resumes_exactly() {
    let _watchdog = testing::watchdog();
    cut_and_resume(false, false);
}

#[test]
fn server_to_client_cut_inside_a_frame_resumes_exactly() {
    let _watchdog = testing::watchdog();
    cut_and_resume(false, true);
}

#[test]
fn both_directions_resume_across_one_cut() {
    let _watchdog = testing::watchdog();
    let at = hello_len() + (0..3).map(frame_len).sum::<u64>() + 10;
    let cut = Cut {
        direction: Direction::Out,
        at,
    };
    let (client, mut c, server, mut s) = cut_pair(cut, 1 << 20);
    for i in 0..5 {
        s.send_bytes(&payload(i)).unwrap();
    }
    // Read before the client sends, so its credits don't come first.
    for i in 0..5 {
        assert_eq!(c.recv(), Some(StreamEvent::Data(payload(i))));
    }
    for i in 0..5 {
        c.send_bytes(&payload(100 + i)).unwrap();
    }
    client.wait_lost();
    server.wait_lost();
    c.end(Status::Ok).unwrap();
    s.end(Status::Ok).unwrap();
    let (_client, _server, _) = reconnect(&c.handle(), &s.handle());
    let (from_server, status) = read_to_end(&mut c);
    assert_eq!((from_server, status), (Vec::new(), Status::Ok));
    let (from_client, status) = read_to_end(&mut s);
    assert_eq!(status, Status::Ok);
    assert_eq!(data(&from_client), all(100..105));
}

#[test]
fn a_server_past_its_cap_answers_a_gap_of_exactly_what_was_lost() {
    let _watchdog = testing::watchdog();
    let cut = Cut {
        direction: Direction::In,
        at: welcome_len() + frame_len(0) + frame_len(1),
    };
    let cap = 3 * LEN;
    let (client, mut c, server, s) = cut_pair(cut, cap);
    for i in 0..4 {
        s.send_bytes(&payload(i)).unwrap();
    }
    client.wait_lost();
    server.wait_lost();
    // While the link is down, new output joins the buffer up to the cap:
    // chunks 0 to 4 go, 5 to 7 stay.
    for i in 4..8 {
        s.send_bytes(&payload(i)).unwrap();
    }
    s.end(Status::Ok).unwrap();
    assert_eq!(s.handle().buffered(), cap as u64);
    assert_eq!(c.recv(), Some(StreamEvent::Data(payload(0))));
    assert_eq!(c.recv(), Some(StreamEvent::Data(payload(1))));
    assert_eq!(c.handle().recv_next(), 2 * LEN as u64);

    let (ours, theirs) = Link::pipe().unwrap();
    let resume = Resume {
        session: TOKEN,
        streams: vec![c.handle().offset()],
    };
    let (client2, welcome, server2) = connect(ours, theirs, Some(resume), Some(s.handle()));
    assert_eq!(
        welcome.streams,
        vec![StreamResume::Gap {
            chan: CHAN,
            recv_next: 0,
            lost: 3 * LEN as u64
        }]
    );
    // Credit starts again at the window, the resent chunks counted
    // against it; the client hasn't read them, so none has come back.
    let resent: u64 = (5..8).map(|i| frame_len(i) - HEADER as u64).sum();
    assert_eq!(
        server2.send_credit(CHAN),
        u64::from(INITIAL_WINDOW) - resent
    );
    client2.resume(&c.handle(), welcome.streams[0]).unwrap();
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    let mut expect = vec![StreamEvent::Gap(3 * LEN as u64)];
    expect.extend((5..8).map(|i| StreamEvent::Data(payload(i))));
    assert_eq!(events, expect);
}

#[test]
fn a_client_refuses_to_keep_more_than_its_cap_while_down() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let c = client.resumable(CHAN, 2 * LEN + 500).unwrap();
    server.close();
    client.wait_lost();
    c.send_bytes(&payload(0)).unwrap();
    c.send_bytes(&payload(1)).unwrap();
    assert_eq!(
        c.send_bytes(&payload(2)),
        Err(MuxError::Overflow {
            chan: CHAN,
            cap: 2 * LEN as u64 + 500
        })
    );
    assert_eq!(c.handle().buffered(), 2 * LEN as u64);
    assert!(!c.handle().is_attached());
}

/// A client, and the raw server it handshook with.
fn raw_server() -> (Mux, RawPeer) {
    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        raw.welcome(BUILD, INITIAL_WINDOW);
        raw
    });
    let (client, _) = Mux::client(ours, quiet(), testing::location(), None).unwrap();
    (client, raw.join().unwrap())
}

fn chunk(offset: u64, bytes: &[u8]) -> Chunk {
    Chunk {
        offset,
        bytes: bytes.to_vec(),
    }
}

#[test]
fn a_receiver_takes_chunks_only_at_recv_next_and_drops_duplicates() {
    let _watchdog = testing::watchdog();
    let (client, mut raw) = raw_server();
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    raw.send(Kind::Data, CHAN, 0, &chunk(0, b"abc"));
    raw.send(Kind::Data, CHAN, 0, &chunk(0, b"abc"));
    raw.send(Kind::Data, CHAN, 0, &chunk(3, b"def"));
    raw.barrier(1);
    assert_eq!(c.recv(), Some(StreamEvent::Data(b"abc".to_vec())));
    assert_eq!(c.recv(), Some(StreamEvent::Data(b"def".to_vec())));
    assert_eq!(c.handle().recv_next(), 6);
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(
        c.poll_recv(&mut cx),
        Poll::Pending,
        "the duplicate was dropped"
    );
    assert!(client.lost().is_none());
}

#[test]
fn a_chunk_past_recv_next_fails_the_stream_as_a_protocol_error() {
    let _watchdog = testing::watchdog();
    let (client, mut raw) = raw_server();
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    raw.send(Kind::Data, CHAN, 0, &chunk(0, b"abc"));
    raw.send(Kind::Data, CHAN, 0, &chunk(4, b"e"));
    match client.wait_lost() {
        Lost::Protocol(why) => assert!(why.contains("jumps past"), "{why}"),
        lost => panic!("not a protocol error: {lost}"),
    }
    // What came whole before the jump is still delivered.
    assert_eq!(c.recv(), Some(StreamEvent::Data(b"abc".to_vec())));
    let Some(StreamEvent::End(Status::Error(e))) = c.recv() else {
        panic!("the stream didn't fail");
    };
    assert_eq!(e.kind, IoKind::InvalidData);
    assert!(e.message.contains("jumps past"), "{}", e.message);
    assert_eq!(c.recv(), None);
    assert!(matches!(
        c.handle().answer(0),
        Err(MuxError::Resume { chan: CHAN, .. })
    ));
}

#[test]
fn chunks_sent_before_the_claim_are_taken_up_by_it() {
    let _watchdog = testing::watchdog();
    let (client, mut raw) = raw_server();
    raw.send(Kind::Data, CHAN, 0, &chunk(0, b"early"));
    raw.send(Kind::End, CHAN, 0, &Status::Ok);
    raw.barrier(1);
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    assert_eq!(c.recv(), Some(StreamEvent::Data(b"early".to_vec())));
    assert_eq!(c.recv(), Some(StreamEvent::End(Status::Ok)));
}

#[test]
fn credit_on_a_resumable_stream_acknowledges_its_recv_next() {
    let _watchdog = testing::watchdog();
    let (client, mut raw) = raw_server();
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    let mut plain = client.stream(CHAN + 1).unwrap();
    let quarter = INITIAL_WINDOW as usize / 4;
    let piece = vec![1u8; 32 * 1024];
    let mut offset = 0;
    while offset < quarter {
        raw.send(Kind::Data, CHAN, 0, &chunk(offset as u64, &piece));
        raw.send_raw(Kind::Data, CHAN + 1, 0, &piece);
        offset += piece.len();
    }
    raw.barrier(1);
    // Arrived, not read: nothing to acknowledge yet.
    assert_eq!(
        (c.handle().unread(), c.handle().recv_next()),
        (offset as u64, 0)
    );
    let mut got = 0;
    while got < offset {
        assert!(matches!(c.recv(), Some(StreamEvent::Data(_))));
        got += piece.len();
    }
    let mut plain_got = 0;
    while plain_got < offset {
        let Some(Event::Data(bytes)) = plain.recv() else {
            panic!("no data");
        };
        plain_got += bytes.len();
    }
    // Each read on the resumable channel is acknowledged, up to all of it;
    // the plain channel's grant carries no position.
    let (mut acked, mut plain_granted) = (0, false);
    while acked < offset as u64 || !plain_granted {
        let ((h, b), _) = raw.recv_kind(Kind::Credit);
        let credit = body::<Credit>(&h, &b).unwrap();
        if h.chan == CHAN {
            let recv_next = credit.recv_next.expect("a resumable credit's position");
            assert!(recv_next > acked && recv_next <= offset as u64);
            acked = recv_next;
        } else {
            assert_eq!((h.chan, credit.recv_next), (CHAN + 1, None));
            plain_granted = true;
        }
    }
}

#[test]
fn a_sender_keeps_no_more_than_window_and_grant_and_drops_what_is_acknowledged() {
    let _watchdog = testing::watchdog();
    let config = Config {
        window: MIN_WINDOW,
        ..quiet()
    };
    let (ours, theirs) = Link::pipe().unwrap();
    let serving = config.clone();
    let server = thread::spawn(move || Mux::server(theirs, serving, testing::accept_any).unwrap());
    let (client, _) = Mux::client(ours, config, testing::location(), None).unwrap();
    let (server, _) = server.join().unwrap();
    let s = server.resumable(CHAN, 1 << 20).unwrap();
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    let reader = thread::spawn(move || {
        let mut n = 0;
        while let Some(StreamEvent::Data(bytes)) = c.recv() {
            n += bytes.len();
            thread::sleep(Duration::from_micros(50));
        }
        n
    });
    let bound = u64::from(MIN_WINDOW + MIN_WINDOW / 4);
    let piece = vec![9u8; 8 * 1024];
    let mut most = 0;
    for _ in 0..(4 * MIN_WINDOW as usize / piece.len()) {
        s.send_bytes(&piece).unwrap();
        let held = s.handle().buffered();
        most = most.max(held);
        assert!(held <= bound, "{held} kept, past {bound}");
    }
    assert!(
        most > u64::from(MIN_WINDOW / 4),
        "the sender ran ahead: {most}"
    );
    s.end(Status::Ok).unwrap();
    assert_eq!(reader.join().unwrap(), 4 * MIN_WINDOW as usize);
    // The End's credit acknowledges everything.
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.handle().buffered() > 0 {
        assert!(
            Instant::now() < deadline,
            "{} still kept",
            s.handle().buffered()
        );
        thread::yield_now();
    }
}

#[test]
fn requests_and_plain_streams_end_at_a_cut_while_a_resumable_stream_waits() {
    let _watchdog = testing::watchdog();
    let cut = Cut {
        direction: Direction::In,
        at: welcome_len() + 200 * 1024,
    };
    let (ours, theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let server = Arc::new(server);
    let serving = server.clone();
    thread::spawn(move || testing::serve(&serving));
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    let mut plain = client.stream(CHAN + 1).unwrap();
    let mut read = client
        .request(
            chan::FS,
            &FsOp::Read {
                path: PathBytes(b"endless".to_vec()),
            },
        )
        .unwrap();
    let status = loop {
        match read.recv().expect("an End first") {
            Event::Data(_) => {}
            Event::End(status) => break status,
        }
    };
    assert_eq!(status, Status::LinkLost);
    assert_eq!(plain.recv(), Some(Event::End(Status::LinkLost)));
    assert!(matches!(client.wait_lost(), Lost::Io(_) | Lost::Eof));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(c.poll_recv(&mut cx), Poll::Pending);
    assert!(!c.handle().is_attached());
}

/// What `reader` gives until the link closes: the end, or the reset a
/// dropped connection may give when this end's bytes were unread at the
/// cut.
fn read_until_closed(reader: &mut dyn std::io::Read) -> Vec<u8> {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return got,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) => {
                assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
                return got;
            }
        }
    }
}

/// Writes `n` bytes into one end of a link cut `cut` on that end and
/// returns what the other end read before the link closed.
fn through_cut(cut: Cut, n: usize) -> (Vec<u8>, Vec<u8>) {
    use std::io::{Read, Write};
    let (mut ours, theirs) = testing::cut(Latency::one_way(Duration::from_millis(1)), cut).unwrap();
    let bytes: Vec<u8> = (0..n).map(|i| (i % 253) as u8).collect();
    let Link {
        reader: mut their_reader,
        writer: mut their_writer,
        ..
    } = theirs;
    let sent = bytes.clone();
    let writer = thread::spawn(move || {
        for piece in sent.chunks(1000) {
            if their_writer.write_all(piece).is_err() {
                break;
            }
        }
        // Holds its end open until the cut closes the other.
        their_writer
    });
    let mut out_written = 0;
    for piece in bytes.chunks(700) {
        if ours.writer.write_all(piece).is_err() {
            break;
        }
        out_written += piece.len();
    }
    let from_ours = read_until_closed(&mut their_reader);
    // A read cut short mid-way is the end, not an error.
    let mut from_theirs = Vec::new();
    ours.reader.read_to_end(&mut from_theirs).unwrap();
    drop(ours);
    within_10s(move || drop(writer.join().unwrap()))
        .expect("the peer's writer is still blocked after the cut");
    assert!(out_written <= n);
    (from_ours, from_theirs)
}

#[test]
fn the_cut_transport_delivers_exactly_the_bytes_before_the_cut_either_way() {
    let _watchdog = testing::watchdog();
    let n = 50_000;
    let expect: Vec<u8> = (0..n).map(|i| (i % 253) as u8).collect();
    let (out, _) = through_cut(
        Cut {
            direction: Direction::Out,
            at: 12_345,
        },
        n,
    );
    assert_eq!(out, expect[..12_345]);
    let (_, inward) = through_cut(
        Cut {
            direction: Direction::In,
            at: 23_456,
        },
        n,
    );
    assert_eq!(inward, expect[..23_456]);
}

#[test]
fn a_resume_takes_the_stream_from_a_link_that_has_not_seen_it_drop() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (old_client, _, old_server) = connect(ours, theirs, None, None);
    let mut c = old_client.resumable(CHAN, 1 << 20).unwrap();
    let s = old_server.resumable(CHAN, 1 << 20).unwrap();
    for i in 0..3 {
        s.send_bytes(&payload(i)).unwrap();
    }
    for i in 0..3 {
        assert_eq!(c.recv(), Some(StreamEvent::Data(payload(i))));
    }
    // Both old muxes still think their link is up.
    let (_client, _server, answer) = reconnect(&c.handle(), &s.handle());
    assert_eq!(
        answer,
        StreamResume::From(fe_remote_proto::StreamOffset {
            chan: CHAN,
            recv_next: 0
        })
    );
    assert!(old_client.lost().is_none() && old_server.lost().is_none());
    old_client.close();
    old_server.close();
    for i in 3..6 {
        s.send_bytes(&payload(i)).unwrap();
    }
    s.end(Status::Ok).unwrap();
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    assert_eq!(data(&events), all(3..6));
    assert!(c.handle().is_attached() && s.handle().is_attached());
}

#[test]
fn a_gap_counts_from_the_offset_the_hello_gave_though_more_was_read_since() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (_old_client, _, _old_server) = connect(ours, theirs, None, None);
    let mut c = _old_client.resumable(CHAN, 1 << 20).unwrap();
    let s = _old_server.resumable(CHAN, 1 << 20).unwrap();
    s.send_bytes(&payload(0)).unwrap();
    s.send_bytes(&payload(1)).unwrap();
    assert_eq!(c.recv(), Some(StreamEvent::Data(payload(0))));
    let offset = c.handle().offset();
    assert_eq!(offset.recv_next, LEN as u64);
    // The old link, not seen to drop, delivers one more after the Hello.
    assert_eq!(c.recv(), Some(StreamEvent::Data(payload(1))));

    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        let (h, b) = raw.recv().unwrap();
        let hello: Hello = body(&h, &b).unwrap();
        let gap = StreamResume::Gap {
            chan: CHAN,
            recv_next: 0,
            lost: 3 * LEN as u64,
        };
        let welcome = Welcome {
            protocol: PROTOCOL,
            build: BUILD.into(),
            window: INITIAL_WINDOW,
            session: TOKEN,
            streams: vec![gap],
        };
        raw.send(Kind::Welcome, chan::CONTROL, 0, &welcome);
        // The resend starts past the gap: byte LEN + 3 LEN.
        raw.send(
            Kind::Data,
            CHAN,
            0,
            &Chunk {
                offset: 4 * LEN as u64,
                bytes: payload(4),
            },
        );
        raw.send(Kind::End, CHAN, 0, &Status::Ok);
        (raw, hello)
    });
    let resume = Resume {
        session: TOKEN,
        streams: vec![offset],
    };
    let (client, welcome) = Mux::client(ours, quiet(), testing::location(), Some(resume)).unwrap();
    let (_raw, hello) = raw.join().unwrap();
    assert_eq!(hello.resume.unwrap().streams, vec![offset]);
    client.resume(&c.handle(), welcome.streams[0]).unwrap();
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    // Read up to 2 LEN; the resend starts at 4 LEN.
    assert_eq!(
        events,
        vec![
            StreamEvent::Gap(2 * LEN as u64),
            StreamEvent::Data(payload(4))
        ]
    );
}

#[test]
fn while_an_answer_stands_a_server_refuses_past_its_cap_and_the_gap_stays_exact() {
    let _watchdog = testing::watchdog();
    let cut = Cut {
        direction: Direction::In,
        at: welcome_len() + frame_len(0) + frame_len(1),
    };
    let cap = 3 * LEN;
    let (client, mut c, server, s) = cut_pair(cut, cap);
    for i in 0..4 {
        s.send_bytes(&payload(i)).unwrap();
    }
    client.wait_lost();
    server.wait_lost();
    for i in 4..8 {
        s.send_bytes(&payload(i)).unwrap();
    }
    for i in 0..2 {
        assert_eq!(c.recv(), Some(StreamEvent::Data(payload(i))));
    }
    // The handshake is under way: the answer is given, the resume not yet.
    let answer = s.handle().answer(2 * LEN as u64).unwrap();
    let gap = StreamResume::Gap {
        chan: CHAN,
        recv_next: 0,
        lost: 3 * LEN as u64,
    };
    assert_eq!(answer, gap);
    assert_eq!(
        s.send_bytes(&payload(8)),
        Err(MuxError::Overflow {
            chan: CHAN,
            cap: cap as u64
        })
    );
    assert_eq!(s.handle().buffered(), cap as u64);
    s.end(Status::Ok).unwrap();
    let (_client, _server, welcomed) = reconnect(&c.handle(), &s.handle());
    assert_eq!(welcomed, gap);
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    let mut expect = vec![StreamEvent::Gap(3 * LEN as u64)];
    expect.extend((5..8).map(|i| StreamEvent::Data(payload(i))));
    assert_eq!(events, expect);
}

#[test]
fn an_answer_withdrawn_lets_the_cap_drop_the_oldest_again() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let s = server.resumable(CHAN, 2 * LEN).unwrap();
    client.close();
    server.wait_lost();
    for i in 0..2 {
        s.send_bytes(&payload(i)).unwrap();
    }
    s.handle().answer(0).unwrap();
    assert!(matches!(
        s.send_bytes(&payload(2)),
        Err(MuxError::Overflow { .. })
    ));
    s.handle().withdraw_answer();
    s.send_bytes(&payload(2)).unwrap();
    assert_eq!(s.handle().buffered(), 2 * LEN as u64);
    assert_eq!(
        s.handle().answer(0).unwrap(),
        StreamResume::Gap {
            chan: CHAN,
            recv_next: 0,
            lost: LEN as u64
        }
    );
}

/// `n` bytes of a long stream, from byte `at`.
fn stream_bytes(at: usize, n: usize) -> Vec<u8> {
    (at..at + n).map(|i| (i % 241) as u8).collect()
}

#[test]
fn repeated_resumes_with_a_stalled_reader_hold_one_window_at_most() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    let s = server.resumable(CHAN, 8 << 20).unwrap();
    let (ch, sh) = (c.handle(), s.handle());
    let window = u64::from(INITIAL_WINDOW);
    let total = 3 * INITIAL_WINDOW as usize;
    let piece = 32 * 1024;
    let sender = thread::spawn(move || {
        for at in (0..total).step_by(piece) {
            s.send_bytes(&stream_bytes(at, piece)).unwrap();
        }
        s.end(Status::Ok).unwrap();
        s
    });
    // The reader stalls: each link fills what its window lets in, and
    // then drops.
    let settle = |c: &ResumeHandle| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while c.unread() + 2 * piece as u64 <= window {
            assert!(Instant::now() < deadline, "only {} arrived", c.unread());
            thread::yield_now();
        }
        thread::sleep(Duration::from_millis(20));
        assert!(
            c.unread() <= window,
            "{} unread, past the window",
            c.unread()
        );
    };
    settle(&ch);
    client.close();
    server.wait_lost();
    let mut links = Vec::new();
    for _ in 0..3 {
        let (client, server, _) = reconnect(&ch, &sh);
        settle(&ch);
        client.close();
        server.wait_lost();
        links.push(server);
    }
    let s = sender.join().unwrap();
    let (_client, _server, _) = reconnect(&ch, &s.handle());
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    assert_eq!(data(&events), stream_bytes(0, total));
}

fn end_len() -> u64 {
    encode(Kind::End, CHAN, 0, &Status::Ok).unwrap().len() as u64
}

#[test]
fn an_end_whose_acknowledgement_a_cut_lost_is_acknowledged_by_the_resume() {
    let _watchdog = testing::watchdog();
    // The link drops just as the End arrives, before the client can
    // acknowledge it.
    let cut = Cut {
        direction: Direction::In,
        at: welcome_len() + frame_len(0) + frame_len(1) + end_len(),
    };
    let (client, mut c, server, s) = cut_pair(cut, 1 << 20);
    s.send_bytes(&payload(0)).unwrap();
    s.send_bytes(&payload(1)).unwrap();
    s.end(Status::Ok).unwrap();
    client.wait_lost();
    server.wait_lost();
    // The End arrived; read once the link is down, nothing can be
    // acknowledged.
    let (events, status) = read_to_end(&mut c);
    assert_eq!((data(&events), status), (all(0..2), Status::Ok));
    assert_eq!(s.handle().buffered(), 2 * LEN as u64);
    let (_client, _server, _) = reconnect(&c.handle(), &s.handle());
    assert_eq!(s.handle().buffered(), 0);
    // The End comes again, and is no second event.
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(c.poll_recv(&mut cx), Poll::Ready(None));
}

#[test]
fn a_stream_dropped_while_down_ends_and_cancels_at_the_resume() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let c = client.resumable(CHAN, 1 << 20).unwrap();
    let mut s = server.resumable(CHAN, 1 << 20).unwrap();
    client.close();
    server.wait_lost();
    let ch = c.handle();
    drop(c);
    let (_client, _server, _) = reconnect(&ch, &s.handle());
    assert_eq!(s.recv(), Some(StreamEvent::End(Status::Ok)));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match s.send_bytes(&payload(0)) {
            Ok(()) => assert!(Instant::now() < deadline, "the Cancel never came"),
            Err(e) => {
                assert_eq!(e, MuxError::Cancelled);
                break;
            }
        }
        thread::yield_now();
    }
}

#[test]
fn a_cut_holds_a_servers_buffer_to_its_cap_with_no_more_sends() {
    let _watchdog = testing::watchdog();
    let cut = Cut {
        direction: Direction::In,
        at: welcome_len() + frame_len(0),
    };
    let (client, _c, server, s) = cut_pair(cut, 2 * LEN);
    for i in 0..5 {
        s.send_bytes(&payload(i)).unwrap();
    }
    client.wait_lost();
    server.wait_lost();
    assert_eq!(s.handle().buffered(), 2 * LEN as u64);
}

#[test]
fn a_cancel_a_cut_lost_while_the_link_seemed_up_goes_again_at_the_resume() {
    let _watchdog = testing::watchdog();
    // The client's chunk 0 goes; the cut takes the first byte after it,
    // which is the Cancel its drop sends.
    let cut = Cut {
        direction: Direction::Out,
        at: hello_len() + frame_len(0) + 1,
    };
    let (client, c, server, mut s) = cut_pair(cut, 1 << 20);
    c.send_bytes(&payload(0)).unwrap();
    let ch = c.handle();
    drop(c);
    client.wait_lost();
    server.wait_lost();
    let (_client, _server, _) = reconnect(&ch, &s.handle());
    let (events, status) = read_to_end(&mut s);
    assert_eq!((data(&events), status), (payload(0), Status::Ok));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match s.send_bytes(&payload(1)) {
            Ok(()) => assert!(Instant::now() < deadline, "the Cancel never came"),
            Err(e) => {
                assert_eq!(e, MuxError::Cancelled);
                break;
            }
        }
        thread::yield_now();
    }
}

#[test]
fn a_client_waits_on_the_link_rather_than_pass_its_cap_so_a_cut_finds_it_within() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let cap = 2 * LEN as u64;
    let c = client.resumable(CHAN, cap as usize).unwrap();
    let mut s = server.resumable(CHAN, 1 << 20).unwrap();
    c.send_bytes(&payload(0)).unwrap();
    c.send_bytes(&payload(1)).unwrap();
    // Credit is plenty; the cap is what holds the third back.
    assert_eq!(c.try_send_bytes(&payload(2)), Err(MuxError::Full(CHAN)));
    client.close();
    server.wait_lost();
    assert_eq!(c.handle().buffered(), cap);
    assert_eq!(
        c.send_bytes(&payload(2)),
        Err(MuxError::Overflow { chan: CHAN, cap })
    );
    let (_client, _server, _) = reconnect(&c.handle(), &s.handle());
    // Reading catches the server up, which acknowledges at once: the
    // client's send waits for that, not for a quarter window's grant.
    let sending = thread::spawn(move || {
        c.send_bytes(&payload(2)).unwrap();
        c
    });
    for i in 0..3 {
        assert_eq!(s.recv(), Some(StreamEvent::Data(payload(i))));
    }
    let c = sending.join().unwrap();
    assert!(c.handle().buffered() <= cap);
}

#[test]
fn an_answer_on_a_link_still_up_keeps_its_gap_through_the_resume() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (old_client, _, old_server) = connect(ours, theirs, None, None);
    let mut c = old_client.resumable(CHAN, 1 << 20).unwrap();
    let cap = 2 * LEN;
    let s = old_server.resumable(CHAN, cap).unwrap();
    // On the link the server may run past its cap: a cut trims it.
    for i in 0..4 {
        s.send_bytes(&payload(i)).unwrap();
    }
    assert_eq!(s.handle().buffered(), 4 * LEN as u64);
    // The client reconnects before either old mux sees the link drop.
    let gap = StreamResume::Gap {
        chan: CHAN,
        recv_next: 0,
        lost: 2 * LEN as u64,
    };
    assert_eq!(s.handle().answer(0).unwrap(), gap);
    // On a link still up nothing is dropped before it's acknowledged: what
    // the answer counted lost goes at the resume.
    assert_eq!(s.handle().buffered(), 4 * LEN as u64);
    // While the answer stands, the cap holds from the start it promised,
    // on the old link too.
    assert_eq!(s.try_send_bytes(&payload(4)), Err(MuxError::Full(CHAN)));
    let (_client, _server, welcomed) = reconnect(&c.handle(), &s.handle());
    assert_eq!(welcomed, gap);
    assert!(old_client.lost().is_none() && old_server.lost().is_none());
    s.send_bytes(&payload(4)).unwrap();
    s.end(Status::Ok).unwrap();
    let (events, status) = read_to_end(&mut c);
    assert_eq!(status, Status::Ok);
    let mut expect = vec![StreamEvent::Gap(2 * LEN as u64)];
    expect.extend((2..5).map(|i| StreamEvent::Data(payload(i))));
    assert_eq!(events, expect);
}

#[test]
fn the_cut_transport_drops_the_link_at_a_boundary_with_nothing_more_sent() {
    let _watchdog = testing::watchdog();
    let n = 20_000;
    let expect: Vec<u8> = (0..n).map(|i| (i % 253) as u8).collect();
    let (out, _) = through_cut(
        Cut {
            direction: Direction::Out,
            at: n as u64,
        },
        n,
    );
    assert_eq!(out, expect);
    let (_, inward) = through_cut(
        Cut {
            direction: Direction::In,
            at: n as u64,
        },
        n,
    );
    assert_eq!(inward, expect);
}

#[test]
fn a_capped_sender_resumes_while_unread_data_remains() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let cap = 2 * LEN as u64;
    let c = client.resumable(CHAN, cap as usize).unwrap();
    let mut s = server.resumable(CHAN, 1 << 20).unwrap();
    c.send_bytes(&payload(0)).unwrap();
    c.send_bytes(&payload(1)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.handle().unread() < cap {
        assert!(
            Instant::now() < deadline,
            "only {} arrived",
            s.handle().unread()
        );
        thread::yield_now();
    }
    // Two chunks unread: the third waits at the cap.
    let (sent_tx, sent_rx) = std::sync::mpsc::channel();
    let sending = thread::spawn(move || {
        c.send_bytes(&payload(2)).unwrap();
        sent_tx.send(()).unwrap();
        c
    });
    assert_eq!(
        sent_rx.recv_timeout(Duration::from_millis(50)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    );
    // The reader takes one, leaves the other, and waits for the sender.
    assert_eq!(s.recv(), Some(StreamEvent::Data(payload(0))));
    sent_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the capped sender never heard the first chunk was read");
    // Chunk 1 is still unread; the third may have arrived behind it.
    assert!(s.handle().unread() >= LEN as u64);
    let c = sending.join().unwrap();
    assert!(c.handle().buffered() <= cap);
    for i in 1..3 {
        assert_eq!(s.recv(), Some(StreamEvent::Data(payload(i))));
    }
}

#[test]
fn an_outward_cut_loses_what_was_still_on_the_wire_inward() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    // Wide margins: a relay may run late under load.
    let latency = Duration::from_secs(2);
    let cut = Cut {
        direction: Direction::Out,
        at: 10,
    };
    let (mut ours, mut theirs) = testing::cut(Latency::one_way(latency), cut).unwrap();
    // Arrives at 2 s, before the cut.
    theirs.writer.write_all(b"before").unwrap();
    thread::sleep(Duration::from_millis(700));
    // Arrives at 2.7 s: the cut.
    ours.writer.write_all(&[7; 10]).unwrap();
    thread::sleep(Duration::from_millis(700));
    // Would arrive at 3.4 s, still on the wire at the cut.
    let _ = theirs.writer.write_all(b"after");
    assert_eq!(read_until_closed(&mut ours.reader), b"before");
    assert_eq!(read_until_closed(&mut theirs.reader), [7; 10]);
}

#[test]
fn an_outward_cut_closes_the_connection_for_a_peer_still_writing() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    let cut = Cut {
        direction: Direction::Out,
        at: 4,
    };
    let (mut ours, mut theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    ours.writer.write_all(b"done").unwrap();
    // Nothing is read on our side, and our end stays open: the cut alone
    // has to close the connection under it.
    assert_eq!(read_until_closed(&mut theirs.reader), b"done");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if theirs.writer.write_all(b"more").is_err() {
            break;
        }
        assert!(Instant::now() < deadline, "the peer can still write");
        thread::sleep(Duration::from_millis(10));
    }
    drop(ours);
}

/// `n` bytes of a pattern.
fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

/// A link capped at 100 kB/s with 50 ms latency: 100 kB takes a second to
/// cross, so a cut at its end comes well after a short write the other way
/// 100 ms in, even with a relay running late under load.
fn slow() -> Latency {
    Latency {
        one_way: Duration::from_millis(50),
        bytes_per_sec: Some(100_000.0),
    }
}

#[test]
fn an_inward_cut_still_carries_what_arrives_before_it_outward() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    let n = 100_000;
    let cut = Cut {
        direction: Direction::In,
        at: n as u64,
    };
    let (mut ours, theirs) = testing::cut(slow(), cut).unwrap();
    let Link {
        reader: mut their_reader,
        writer: mut their_writer,
        ..
    } = theirs;
    let writing = thread::spawn(move || {
        their_writer.write_all(&pattern(n)).unwrap();
        their_writer
    });
    // The cut is scheduled once the relay has read the n bytes, for when
    // they arrive, about 1.05 s in.
    thread::sleep(Duration::from_millis(100));
    ours.writer.write_all(b"early").unwrap();
    assert_eq!(read_until_closed(&mut their_reader), b"early");
    assert_eq!(read_until_closed(&mut ours.reader), pattern(n));
    drop(writing.join().unwrap());
}

#[test]
fn an_outward_cut_still_carries_what_arrives_before_it_inward() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    let n = 100_000;
    let cut = Cut {
        direction: Direction::Out,
        at: n as u64,
    };
    let (mut ours, mut theirs) = testing::cut(slow(), cut).unwrap();
    let start = Instant::now();
    ours.writer.write_all(&pattern(n)).unwrap();
    thread::sleep(Duration::from_millis(100));
    theirs.writer.write_all(b"early").unwrap();
    assert_eq!(read_until_closed(&mut ours.reader), b"early");
    // Their end is read only now, after the cut.
    assert_eq!(read_until_closed(&mut theirs.reader), pattern(n));
    // 100 kB through the shaper, then the latency.
    assert!(start.elapsed() >= Duration::from_millis(1050));
}

#[test]
fn an_inward_cut_ends_the_link_though_the_peer_stopped_reading() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    let cut = Cut {
        direction: Direction::In,
        at: 10,
    };
    let (mut ours, mut theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    // More than the socket holds, which the peer never reads.
    ours.writer.write_all(&pattern(8 << 20)).unwrap();
    thread::sleep(Duration::from_millis(100));
    theirs.writer.write_all(&[9; 10]).unwrap();
    assert_eq!(read_until_closed(&mut ours.reader), [9; 10]);
    let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        drop(ours);
        dropped_tx.send(()).unwrap();
    });
    dropped_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("dropping the cut end hung");
    let deadline = Instant::now() + Duration::from_secs(10);
    while theirs.writer.write_all(b"more").is_ok() {
        assert!(Instant::now() < deadline, "the peer can still write");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_write_across_an_outward_cut_takes_only_the_time_of_what_goes() {
    let _watchdog = testing::watchdog();
    use std::io::Write;
    let latency = Latency {
        one_way: Duration::ZERO,
        bytes_per_sec: Some(10_000.0),
    };
    let cut = Cut {
        direction: Direction::Out,
        at: 1_000,
    };
    let (mut ours, mut theirs) = testing::cut(latency, cut).unwrap();
    let start = Instant::now();
    // 1000 bytes cross in 100 ms; the other 999 000 never go, so they take
    // no time (stamped whole, the cut would come 100 s in).
    ours.writer.write_all(&pattern(1_000_000)).unwrap();
    thread::sleep(Duration::from_millis(500));
    // After the cut: lost.
    let _ = theirs.writer.write_all(b"late");
    assert_eq!(read_until_closed(&mut theirs.reader), pattern(1_000));
    assert_eq!(read_until_closed(&mut ours.reader), b"");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

/// Waits up to 10 s for `f` on a thread of its own: `None` if it hasn't
/// returned by then.
fn within_10s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

#[test]
fn a_reader_ahead_on_the_old_link_past_the_resend_lets_the_stream_go_on() {
    let _watchdog = testing::watchdog();
    // Link A: the server's stream sends three windows to a raw client that
    // grants credit but acknowledges nothing, so it keeps them all.
    let (ours, theirs) = Link::pipe().unwrap();
    let serving = thread::spawn(move || Mux::server(theirs, quiet(), testing::accept_any).unwrap());
    let mut raw_a = RawPeer::new(ours);
    raw_a.hello(BUILD, INITIAL_WINDOW);
    let (server_a, _) = serving.join().unwrap();
    let s = server_a.resumable(CHAN, 8 << 20).unwrap();
    let total = 3 * INITIAL_WINDOW as usize;
    let piece = 32 * 1024;
    let sending = thread::spawn(move || {
        for at in (0..total).step_by(piece) {
            s.send_bytes(&stream_bytes(at, piece)).unwrap();
        }
        s
    });
    let mut chunks = Vec::new();
    let mut got = 0;
    while got < total {
        let ((h, b), _) = raw_a.recv_kind(Kind::Data);
        let c: Chunk = body(&h, &b).unwrap();
        got += c.bytes.len();
        let grant = Credit {
            bytes: h.body_len as u32,
            recv_next: Some(0),
        };
        raw_a.send(Kind::Credit, CHAN, 0, &grant);
        chunks.push(c);
    }
    let s = sending.join().unwrap();
    assert_eq!(s.handle().buffered(), total as u64);
    raw_a.hang_up();
    server_a.wait_lost();

    // Link B: the client reads the first chunk, says where it is (as its
    // Hello would), then reads the rest on the old link.
    let (client_b, mut raw_b) = raw_server();
    let mut c = client_b.resumable(CHAN, 1 << 20).unwrap();
    let feeding = thread::spawn(move || {
        let mut credit = u64::from(INITIAL_WINDOW);
        for chunk in chunks {
            let n = encoded_len(&chunk).unwrap() as u64;
            while credit < n {
                let ((h, b), _) = raw_b.recv_kind(Kind::Credit);
                credit += u64::from(body::<Credit>(&h, &b).unwrap().bytes);
            }
            credit -= n;
            raw_b.send(Kind::Data, CHAN, 0, &chunk);
        }
        raw_b
    });
    assert_eq!(c.recv(), Some(StreamEvent::Data(stream_bytes(0, piece))));
    let offset = c.handle().offset();
    assert_eq!(offset.recv_next, piece as u64);
    let mut read = piece;
    while read < total {
        let Some(StreamEvent::Data(bytes)) = c.recv() else {
            panic!("data");
        };
        assert_eq!(bytes, stream_bytes(read, bytes.len()));
        read += bytes.len();
    }
    let _raw_b = feeding.join().unwrap();

    // Link C: the server resends from the offset, a window at a time; the
    // client, which read it all, acknowledges past what's queued.
    let (ours, theirs) = Link::pipe().unwrap();
    let resume = Resume {
        session: TOKEN,
        streams: vec![offset],
    };
    let (client_c, welcome, _server_c) = connect(ours, theirs, Some(resume), Some(s.handle()));
    client_c.resume(&c.handle(), welcome.streams[0]).unwrap();
    let ended = within_10s(move || {
        s.send_bytes(b"tail").unwrap();
        s.end(Status::Ok).unwrap();
        s
    });
    assert!(ended.is_some(), "the server's stream never caught up");
    let read = within_10s(move || read_to_end(&mut c));
    let (events, status) = read.expect("the client never got the End");
    assert_eq!(
        (events, status),
        (vec![StreamEvent::Data(b"tail".to_vec())], Status::Ok)
    );
}

#[test]
fn a_cancel_while_an_ended_stream_waits_to_resend_sends_its_end() {
    let _watchdog = testing::watchdog();
    // The server keeps two windows and has ended; the link dropped before
    // the client read any of it.
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let _c = client.resumable(CHAN, 1 << 20).unwrap();
    let s = server.resumable(CHAN, 8 << 20).unwrap();
    let window = INITIAL_WINDOW as usize;
    let piece = 32 * 1024;
    // Half a window goes on the link, unread; the rest while it's down.
    for at in (0..window / 2).step_by(piece) {
        s.send_bytes(&stream_bytes(at, piece)).unwrap();
    }
    client.close();
    server.wait_lost();
    for at in (window / 2..2 * window).step_by(piece) {
        s.send_bytes(&stream_bytes(at, piece)).unwrap();
    }
    s.end(Status::Ok).unwrap();

    // The client comes back raw: the resend fills its window and waits
    // for credit, the End behind it. It cancels instead of granting more.
    let (ours, theirs) = Link::pipe().unwrap();
    let handle = s.handle();
    let serving = thread::spawn(move || {
        let mut asked = None;
        let (mux, _) = Mux::server(theirs, quiet(), |hello| {
            let offset = hello.resume.as_ref().unwrap().streams[0];
            asked = Some(offset);
            let answer = handle.answer(offset.recv_next).map_err(|e| e.to_string())?;
            Ok(Accept {
                session: TOKEN,
                streams: vec![answer],
            })
        })
        .unwrap();
        mux.resume(&handle, StreamResume::From(asked.unwrap()))
            .unwrap();
        mux
    });
    let mut raw = RawPeer::new(ours);
    let hello = Hello {
        protocol: PROTOCOL,
        build: BUILD.into(),
        window: INITIAL_WINDOW,
        resume: Some(Resume {
            session: TOKEN,
            streams: vec![StreamOffset {
                chan: CHAN,
                recv_next: 0,
            }],
        }),
        location: testing::location(),
        reconnect_grace: None,
    };
    raw.send(Kind::Hello, chan::CONTROL, 0, &hello);
    let (h, _) = raw.recv().unwrap();
    assert_eq!(h.kind, Kind::Welcome);
    let _server = serving.join().unwrap();
    raw.recv_kind(Kind::Data);
    raw.send_raw(Kind::Cancel, CHAN, 0, &[]);
    let ended = within_10s(move || {
        loop {
            let (h, b) = raw.recv().expect("the link ended");
            if h.chan == CHAN && h.kind == Kind::End {
                return body::<Status>(&h, &b).unwrap();
            }
        }
    });
    assert_eq!(ended, Some(Status::Ok), "the End never came");
    drop(s);
}

#[test]
fn a_failed_handshake_on_a_live_link_costs_nothing_at_a_later_disconnect() {
    let _watchdog = testing::watchdog();
    let (ours, theirs) = Link::pipe().unwrap();
    let (client, _, server) = connect(ours, theirs, None, None);
    let mut c = client.resumable(CHAN, 1 << 20).unwrap();
    let cap = 2 * LEN;
    let s = server.resumable(CHAN, cap).unwrap();
    for i in 0..4 {
        s.send_bytes(&payload(i)).unwrap();
    }
    // A handshake on another link is answered, then fails.
    let gap = StreamResume::Gap {
        chan: CHAN,
        recv_next: 0,
        lost: 2 * LEN as u64,
    };
    assert_eq!(s.handle().answer(0).unwrap(), gap);
    s.handle().withdraw_answer();
    // The link is still up: every byte is still kept until it's read.
    assert_eq!(s.handle().buffered(), 4 * LEN as u64);
    for i in 0..4 {
        assert_eq!(c.recv(), Some(StreamEvent::Data(payload(i))));
    }
    // Then the link drops for real.
    client.close();
    server.wait_lost();
    s.send_bytes(&payload(4)).unwrap();
    s.end(Status::Ok).unwrap();
    let (_client, _server, welcomed) = reconnect(&c.handle(), &s.handle());
    assert!(matches!(welcomed, StreamResume::From(_)), "{welcomed:?}");
    let (events, status) = read_to_end(&mut c);
    assert_eq!(
        (events, status),
        (vec![StreamEvent::Data(payload(4))], Status::Ok)
    );
}
