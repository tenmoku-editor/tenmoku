//! A dropped client's hang-up reaches the daemon: its session goes
//! detached rather than waiting on a link that is gone.

#![cfg(unix)]

mod common;

use common::{Host, client_config, handshake, run_daemon, socket_link, wait_within};
use std::io::Read as _;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tenmoku_server::Config;

const CLIENTS: usize = 8;
const ROUNDS: usize = 40;

#[test]
fn a_dropped_clients_hangup_reaches_the_daemon() {
    let host = Host::new();
    let running = run_daemon(&host, Config::default());
    let daemon = &running.daemon;
    let paths = host.paths();
    // Many at once: the hang-up of a client whose reader is parked in a
    // read can go unseen by the daemon's read when this races.
    thread::scope(|scope| {
        for _ in 0..CLIENTS {
            scope.spawn(|| {
                for _ in 0..ROUNDS {
                    let (client, welcome) =
                        handshake(socket_link(&paths), client_config(), None).unwrap();
                    let token = welcome.session;
                    drop(client);
                    assert!(
                        wait_within(daemon, Duration::from_secs(20), |s| s
                            .session(token)
                            .is_some_and(|s| !s.attached)),
                        "the daemon never saw the client hang up: {:?}",
                        daemon.snapshot()
                    );
                }
            });
        }
    });
}

/// On macOS a read just going to sleep can miss the shutdown of its socket
/// and sleep on for as long as anything holds the other end open.
#[test]
fn a_links_read_ends_when_its_socket_is_shut() {
    const TRIES: u32 = 10_000;
    thread::scope(|scope| {
        for _ in 0..CLIENTS {
            scope.spawn(|| {
                for i in 0..TRIES {
                    // Held past the read, so no close ends it.
                    let (ours, theirs) = UnixStream::pair().unwrap();
                    let mut link = tenmoku_server::socket_link(theirs).unwrap();
                    let (reading, is_reading) = mpsc::channel();
                    let (ended, has_ended) = mpsc::channel();
                    thread::spawn(move || {
                        reading.send(()).unwrap();
                        let _ = ended.send(link.reader.read(&mut [0; 8]).unwrap());
                    });
                    is_reading.recv().unwrap();
                    // Somewhere around the moment the read goes to sleep.
                    for _ in 0..i % 4_000 {
                        std::hint::spin_loop();
                    }
                    ours.shutdown(Shutdown::Both).unwrap();
                    let read = has_ended.recv_timeout(Duration::from_secs(20));
                    assert_eq!(read, Ok(0), "try {i}: the read never saw the shutdown");
                }
            });
        }
    });
}
