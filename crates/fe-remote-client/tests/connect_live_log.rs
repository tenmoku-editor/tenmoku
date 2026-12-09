//! The connection log while a connect runs (T2055 review F8): a handle
//! the caller keeps reads ssh's stderr and the bootstrap's transcript
//! before `connect` returns.

#![cfg(unix)]

mod common;

use common::{Host, States, no_prompts, release, server_archive};
use fe_remote_client::{Cancel, ConnectError, Log};
use fe_remote_proto::BUILD;
use std::ffi::OsString;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn the_log_reads_while_the_connect_is_blocked() {
    let host = Host::new();
    // An ssh that says something, then never gets through.
    let prelude = [
        "sh",
        "-c",
        "echo 'ssh: still trying' >&2; exec sleep 600",
        "sh",
    ]
    .map(OsString::from)
    .to_vec();
    let connector = host.connector(
        host.transport(prelude),
        release(server_archive(BUILD, &[], 0)),
        no_prompts(),
    );
    let (log, cancel, states) = (Log::default(), Cancel::new(), States::default());
    let (woken, wakes) = mpsc::channel();
    log.watch(move || {
        woken.send(()).ok();
    });
    let (done, ended) = mpsc::channel();
    let thread = {
        let (log, cancel) = (log.clone(), cancel.clone());
        std::thread::spawn(move || {
            done.send(connector.connect_logged(&cancel, log, states.recorder()))
                .ok();
        })
    };

    let deadline = Instant::now() + Duration::from_secs(10);
    while !(log.text().contains("ssh: still trying") && log.text().contains("bootstrap: ")) {
        assert!(Instant::now() < deadline, "no lines yet: {:?}", log.text());
        wakes.recv_timeout(Duration::from_millis(100)).ok();
    }
    assert!(ended.try_recv().is_err(), "the connect is still blocked");

    cancel.cancel();
    let failed = ended
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .err()
        .unwrap();
    thread.join().unwrap();
    assert!(matches!(failed.error, ConnectError::Cancelled { .. }));
    // The handle and the Failed are one log.
    assert_eq!(failed.log, log.text());
    assert!(failed.log.ends_with("cancelled\n"), "{}", failed.log);
}
