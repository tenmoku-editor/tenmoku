//! Each session's grace comes from the `Hello` that attached it, held to
//! 1-60 minutes, with `Config::grace` for a `Hello` that names none (D § 7).

#![cfg(unix)]

mod common;

use common::{Host, client_config, handshake, run_daemon, socket_link};
use fe_remote_proto::{Config as MuxConfig, SessionToken};
use std::time::Duration;
use tenmoku_server::{Config, MAX_GRACE, MIN_GRACE};

const MS: Duration = Duration::from_millis(1);
const MINUTE: Duration = Duration::from_secs(60);

/// A session of `running`'s daemon whose client asked for `grace` minutes,
/// attached and then hung up.
fn detached_session(running: &common::Running, host: &Host, grace: Option<u32>) -> SessionToken {
    let config = MuxConfig {
        reconnect_grace: grace,
        ..client_config()
    };
    let (client, welcome) = handshake(socket_link(&host.paths()), config, None).unwrap();
    let token = welcome.session;
    let daemon = &running.daemon;
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| s.attached)));
    drop(client);
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));
    token
}

/// Moves the clock on by `by` and returns which of `sessions` are left.
fn advance(running: &common::Running, by: Duration, sessions: &[SessionToken]) -> Vec<bool> {
    running.clock.advance(by);
    assert!(running.daemon.settle());
    let snapshot = running.daemon.snapshot();
    sessions
        .iter()
        .map(|t| snapshot.session(*t).is_some())
        .collect()
}

#[test]
fn each_session_ends_at_its_own_grace() {
    let host = Host::new();
    let default = 5 * MINUTE;
    let running = run_daemon(
        &host,
        Config {
            grace: default,
            ..Config::default()
        },
    );
    let short = detached_session(&running, &host, Some(1));
    let unnamed = detached_session(&running, &host, None);
    let both = [short, unnamed];

    assert_eq!(advance(&running, MINUTE - MS, &both), [true, true]);
    assert_eq!(advance(&running, MS, &both), [false, true]);
    assert_eq!(
        advance(&running, default - MINUTE - MS, &both),
        [false, true]
    );
    assert_eq!(advance(&running, MS, &both), [false, false]);
}

#[test]
fn a_grace_outside_one_to_sixty_minutes_is_clamped() {
    assert_eq!((MIN_GRACE, MAX_GRACE), (MINUTE, 60 * MINUTE));
    let host = Host::new();
    let running = run_daemon(&host, Config::default());
    let zero = detached_session(&running, &host, Some(0));
    let long = detached_session(&running, &host, Some(24 * 60));
    let both = [zero, long];

    assert_eq!(advance(&running, MIN_GRACE - MS, &both), [true, true]);
    assert_eq!(advance(&running, MS, &both), [false, true]);
    assert_eq!(
        advance(&running, MAX_GRACE - MIN_GRACE - MS, &both),
        [false, true]
    );
    assert_eq!(advance(&running, MS, &both), [false, false]);
}
