//! A dropped client's hang-up reaches the daemon: its session goes
//! detached rather than waiting on a link that is gone.

#![cfg(unix)]

mod common;

use common::{Host, client_config, handshake, run_daemon, socket_link, wait_within};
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
