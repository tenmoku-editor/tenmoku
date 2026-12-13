//! A resumable stream's hang-up signal: the peer's `End` or `Cancel` stops
//! it without anyone reading the stream, a lost link doesn't, and what
//! arrives on the link a resume took up does.

use fe_remote_proto::testing::{self, RawPeer};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    BUILD, Config, Hello, Kind, Link, Mux, PROTOCOL, ResumableStream, Resume, SessionToken, Status,
    StreamResume, Welcome, body, chan,
};
use std::thread;

const CHAN: u16 = chan::FIRST_DYNAMIC;
const TOKEN: SessionToken = SessionToken([5; 16]);

fn quiet() -> Config {
    Config {
        heartbeat: None,
        ..Config::default()
    }
}

/// A client with its stream, and the raw server it handshook with.
fn raw_pair() -> (Mux, ResumableStream, RawPeer) {
    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        raw.welcome(BUILD, INITIAL_WINDOW);
        raw
    });
    let (client, _) = Mux::client(ours, quiet(), testing::location(), None).unwrap();
    let stream = client.resumable(CHAN, 1 << 20).unwrap();
    (client, stream, raw.join().unwrap())
}

/// Waits for `signal` on a thread of its own, so a hang is a failed join
/// and not a stuck test.
fn waits(signal: fe_remote_proto::StopSignal) -> thread::JoinHandle<bool> {
    thread::spawn(move || signal.wait())
}

#[test]
fn the_peers_end_stops_an_unread_stream() {
    let _watchdog = testing::watchdog();
    let (_client, stream, mut raw) = raw_pair();
    let signal = stream.hang_up_signal();
    assert!(!signal.is_stopped());
    let waiting = waits(signal.clone());
    raw.send(Kind::End, CHAN, 0, &Status::Ok);
    assert!(waiting.join().unwrap());
    assert!(signal.is_stopped());
}

#[test]
fn release_ends_the_wait_with_false_and_a_drop_stops_it() {
    let _watchdog = testing::watchdog();
    let (_client, stream, _raw) = raw_pair();
    let signal = stream.hang_up_signal();
    let waiting = waits(signal.clone());
    signal.release();
    assert!(!waiting.join().unwrap());
    let other = stream.hang_up_signal();
    let waiting = waits(other);
    drop(stream);
    assert!(waiting.join().unwrap());
}

#[test]
fn the_peers_cancel_stops_it() {
    let _watchdog = testing::watchdog();
    let (_client, stream, mut raw) = raw_pair();
    let signal = stream.hang_up_signal();
    let waiting = waits(signal.clone());
    raw.send_raw(Kind::Cancel, CHAN, 0, &[]);
    assert!(waiting.join().unwrap());
    assert!(signal.is_stopped());
}

#[test]
fn a_cut_link_is_not_a_hang_up() {
    let _watchdog = testing::watchdog();
    let (client, stream, raw) = raw_pair();
    let signal = stream.hang_up_signal();
    drop(raw);
    client.wait_lost();
    assert!(!signal.is_stopped());
    let waiting = waits(signal.clone());

    // The next link answers the resume, then the peer hangs up on it.
    let (ours, theirs) = Link::pipe().unwrap();
    let offset = stream.handle().offset();
    let server = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        let (h, b) = raw.recv().unwrap();
        let _: Hello = body(&h, &b).unwrap();
        let welcome = Welcome {
            protocol: PROTOCOL,
            build: BUILD.into(),
            window: INITIAL_WINDOW,
            session: TOKEN,
            streams: vec![StreamResume::From(fe_remote_proto::StreamOffset {
                chan: CHAN,
                recv_next: 0,
            })],
        };
        raw.send(Kind::Welcome, chan::CONTROL, 0, &welcome);
        raw
    });
    let resume = Resume {
        session: TOKEN,
        streams: vec![offset],
    };
    let (next, welcome) = Mux::client(ours, quiet(), testing::location(), Some(resume)).unwrap();
    let mut raw = server.join().unwrap();
    next.resume(&stream.handle(), welcome.streams[0]).unwrap();
    assert!(!signal.is_stopped(), "resuming is not a hang-up");
    raw.send_raw(Kind::Cancel, CHAN, 0, &[]);
    assert!(waiting.join().unwrap());
}

#[test]
fn an_end_received_before_a_cut_stays_a_hang_up_after_the_resume() {
    let _watchdog = testing::watchdog();
    let (client, stream, mut raw) = raw_pair();
    let signal = stream.hang_up_signal();
    // The End is received and not read, then the link is cut.
    raw.send(Kind::End, CHAN, 0, &Status::Ok);
    raw.barrier(1);
    assert!(signal.is_stopped());
    drop(raw);
    client.wait_lost();
    assert!(signal.is_stopped(), "a lost link keeps it");

    // The resume clears the unread End to come again: it isn't resent.
    let (ours, theirs) = Link::pipe().unwrap();
    let offset = stream.handle().offset();
    let server = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        let (h, b) = raw.recv().unwrap();
        let _: Hello = body(&h, &b).unwrap();
        let welcome = Welcome {
            protocol: PROTOCOL,
            build: BUILD.into(),
            window: INITIAL_WINDOW,
            session: TOKEN,
            streams: vec![StreamResume::From(fe_remote_proto::StreamOffset {
                chan: CHAN,
                recv_next: 0,
            })],
        };
        raw.send(Kind::Welcome, chan::CONTROL, 0, &welcome);
        raw
    });
    let resume = Resume {
        session: TOKEN,
        streams: vec![offset],
    };
    let (next, welcome) = Mux::client(ours, quiet(), testing::location(), Some(resume)).unwrap();
    let _raw = server.join().unwrap();
    next.resume(&stream.handle(), welcome.streams[0]).unwrap();
    assert!(signal.is_stopped(), "the End is remembered across a resume");
    assert!(signal.wait());
}
