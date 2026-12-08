//! The testing link's cut (`testing::cut`) and its writer: the connection
//! closes at the cut whatever the writer is doing, only a cut link retries a
//! write that timed out, and what arrives before a cut is delivered.

use fe_remote_proto::Link;
use fe_remote_proto::testing::{self, Cut, Direction, Latency};
use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_secs(2);

/// Writes to a link until a write fails: whether one did within [`SOON`].
fn closes(writer: &mut dyn Write) -> bool {
    let deadline = Instant::now() + SOON;
    while Instant::now() < deadline {
        if writer.write_all(&[0]).is_err() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

fn inward(at: u64) -> (Link, Link) {
    let cut = Cut {
        direction: Direction::In,
        at,
    };
    testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap()
}

#[test]
fn a_cut_closes_after_the_pump_exits() {
    let _watchdog = testing::watchdog();
    let (mut ours, mut theirs) = inward(4);
    // The peer closes its read half, so nothing carries our writes on.
    drop(theirs.reader);
    let _ = ours.writer.write_all(b"lost");
    drop(ours.writer);
    theirs.writer.write_all(b"1234").unwrap();
    let mut got = Vec::new();
    ours.reader.read_to_end(&mut got).unwrap();
    assert_eq!(got, b"1234");
    assert!(closes(&mut theirs.writer), "the peer can still write");
}

#[test]
fn a_cut_closes_during_partial_writes() {
    let _watchdog = testing::watchdog();
    let (mut ours, theirs) = inward(4);
    let Link {
        mut reader,
        mut writer,
        ..
    } = theirs;
    ours.writer.write_all(&vec![7; 32 << 20]).unwrap();
    // The peer takes a little at a time, long past the cut.
    let (started, has_started) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = [0; 4096];
        while reader.read(&mut buf).is_ok_and(|n| n > 0) {
            let _ = started.send(());
            thread::sleep(Duration::from_millis(1));
        }
    });
    has_started.recv_timeout(SOON).unwrap();
    writer.write_all(b"1234").unwrap();
    assert!(closes(&mut writer), "the peer can still write");
}

/// A writer that only ever fails with `.0`.
struct Fails(io::ErrorKind);

impl Write for Fails {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(self.0.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_timeout_ends_an_uncut_link() {
    let _watchdog = testing::watchdog();
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut] {
        let link = Link::new(io::empty(), Fails(kind));
        let mut link = testing::delayed(link, Latency::one_way(Duration::from_millis(1)));
        link.writer.write_all(b"bytes").unwrap();
        let (done, is_done) = mpsc::channel();
        thread::spawn(move || {
            // The pump gives up, and the writer's end shows it.
            let ended = closes(&mut link.writer);
            drop(link);
            let _ = done.send(ended);
        });
        assert_eq!(is_done.recv_timeout(SOON * 2), Ok(true), "{kind:?}");
    }
}

#[test]
fn a_buffer_crossing_the_cut_delivers_its_prefix() {
    let _watchdog = testing::watchdog();
    // At 20 000 B/s the buffer takes 1 s and the cut's bytes 0.5 s.
    let latency = Latency {
        one_way: Duration::ZERO,
        bytes_per_sec: Some(20_000.0),
    };
    let sent: Vec<u8> = (0..20_000).map(|i| (i % 251) as u8).collect();
    for direction in [Direction::In, Direction::Out] {
        let cut = Cut {
            direction,
            at: 10_000,
        };
        let (mut ours, mut theirs) = testing::cut(latency, cut).unwrap();
        // The buffer goes against the cut, and is on the wire first.
        let (against, along) = match direction {
            Direction::Out => (&mut theirs, &mut ours),
            Direction::In => (&mut ours, &mut theirs),
        };
        let first = Instant::now();
        against.writer.write_all(&sent).unwrap();
        thread::sleep(Duration::from_millis(50));
        // The cut comes 0.5 s after this write, so the buffer has had that
        // and the gap between the writes: about 11 000 bytes.
        let arriving = first.elapsed() + Duration::from_millis(500);
        let expected = (arriving.as_secs_f64() * 20_000.0) as usize;
        along.writer.write_all(&[0; 10_000]).unwrap();
        let mut got = Vec::new();
        along.reader.read_to_end(&mut got).unwrap();
        // One side of the wire is stamped by a relay thread, which may
        // run late: 100 ms either way.
        assert!(
            got.len().abs_diff(expected) <= 2_000,
            "{direction:?} cut: {} bytes arrived, about {expected} expected",
            got.len()
        );
        assert_eq!(got, sent[..got.len()]);
    }
}

#[test]
fn a_peer_reading_after_the_cut_gets_all_that_arrived() {
    let _watchdog = testing::watchdog();
    // More than any socket buffer holds.
    let sent: Vec<u8> = (0..4 << 20).map(|i| (i % 251) as u8).collect();
    let cut = Cut {
        direction: Direction::Out,
        at: sent.len() as u64,
    };
    let (mut ours, mut theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    ours.writer.write_all(&sent).unwrap();
    thread::sleep(Duration::from_millis(500));
    // The link has closed, though the peer has read nothing yet.
    assert!(closes(&mut theirs.writer), "the peer can still write");
    let mut got = Vec::new();
    theirs.reader.read_to_end(&mut got).unwrap();
    assert_eq!(got.len(), sent.len());
    assert!(got == sent);
}

#[test]
fn a_buffer_due_after_the_cut_ends_the_link_only_at_the_cut() {
    let _watchdog = testing::watchdog();
    let latency = Duration::from_secs(1);
    for direction in [Direction::In, Direction::Out] {
        let cut = Cut { direction, at: 4 };
        let (mut ours, mut theirs) = testing::cut(Latency::one_way(latency), cut).unwrap();
        let (against, along) = match direction {
            Direction::Out => (&mut theirs, &mut ours),
            Direction::In => (&mut ours, &mut theirs),
        };
        let start = Instant::now();
        along.writer.write_all(b"1234").unwrap();
        thread::sleep(Duration::from_millis(300));
        // Due a latency from now, all of it after the cut.
        against.writer.write_all(b"late").unwrap();
        let mut got = Vec::new();
        along.reader.read_to_end(&mut got).unwrap();
        assert!(got.is_empty(), "{direction:?} cut: {got:?}");
        assert!(
            start.elapsed() >= latency,
            "{direction:?} cut: the end came after {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn an_empty_write_does_not_end_the_peers_reading() {
    let _watchdog = testing::watchdog();
    let (mut ours, mut theirs) = inward(4);
    assert_eq!(ours.writer.write(&[]).unwrap(), 0);
    ours.writer.write_all(b"more").unwrap();
    let mut got = [0; 4];
    theirs.reader.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"more");
}
