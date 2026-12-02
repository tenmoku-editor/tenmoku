//! `StopSignal`: a wait ends when the stream's sender must stop, and when
//! the stream itself is dropped, ended or not; a hang-up's, when the peer
//! ends its direction too.

use crate::testing::{self, accept_any};
use crate::{Config, Link, Mux, Status, chan};
use std::thread;

fn quiet() -> Config {
    Config {
        heartbeat: None,
        ..Config::default()
    }
}

/// A client and a server over a pipe.
fn pair() -> (Mux, Mux) {
    let (ours, theirs) = Link::pipe().unwrap();
    let server = thread::spawn(move || Mux::server(theirs, quiet(), accept_any).unwrap().0);
    let client = Mux::client(ours, quiet(), testing::location(), None)
        .unwrap()
        .0;
    (client, server.join().unwrap())
}

/// Runs `wait` on a thread, then `then`, and gives `wait`'s answer.
fn waited(signal: super::StopSignal, then: impl FnOnce()) -> bool {
    let waiting = thread::spawn(move || signal.wait());
    // Ends whether the wait has begun yet or not: it looks first.
    then();
    waiting.join().unwrap()
}

#[test]
fn dropping_an_open_stream_ends_the_wait() {
    let (client, _server) = pair();
    let stream = client.stream(chan::FIRST_DYNAMIC).unwrap();
    let signal = stream.stop_signal();
    assert!(!signal.is_stopped());
    assert!(waited(signal.clone(), || drop(stream)));
    assert!(signal.is_stopped());
}

#[test]
fn dropping_a_stream_ended_both_ways_ends_the_wait() {
    let (client, server) = pair();
    let mut ours = client.stream(chan::FIRST_DYNAMIC).unwrap();
    let mut theirs = server.stream(chan::FIRST_DYNAMIC).unwrap();
    ours.end(Status::Ok).unwrap();
    theirs.end(Status::Ok).unwrap();
    assert_eq!(theirs.recv(), Some(crate::Event::End(Status::Ok)));
    assert_eq!(ours.recv(), Some(crate::Event::End(Status::Ok)));
    let signal = ours.stop_signal();
    // Both directions are done: the drop retires the route.
    assert!(waited(signal, || drop(ours)));
}

#[test]
fn a_cancel_from_the_peer_ends_the_wait() {
    let (client, server) = pair();
    let ours = client.stream(chan::FIRST_DYNAMIC).unwrap();
    let theirs = server.stream(chan::FIRST_DYNAMIC).unwrap();
    assert!(waited(ours.stop_signal(), || theirs.cancel()));
}

#[test]
fn a_lost_link_ends_the_wait() {
    let (client, server) = pair();
    let ours = client.stream(chan::FIRST_DYNAMIC).unwrap();
    assert!(waited(ours.stop_signal(), || drop(server)));
}

#[test]
fn a_release_ends_the_wait_with_false() {
    let (client, _server) = pair();
    let ours = client.stream(chan::FIRST_DYNAMIC).unwrap();
    let signal = ours.stop_signal();
    assert!(!waited(signal.clone(), || signal.release()));
    assert!(!signal.wait());
}

#[test]
fn the_peers_end_ends_a_hang_up_wait_with_data_still_unread() {
    let (client, server) = pair();
    let ours = client.stream(chan::FIRST_DYNAMIC).unwrap();
    let theirs = server.stream(chan::FIRST_DYNAMIC).unwrap();
    theirs.send_bytes(b"unread").unwrap();
    let hang_up = ours.hang_up_signal();
    assert!(!hang_up.is_stopped());
    assert!(waited(hang_up, || theirs.end(Status::Ok).unwrap()));
    // It only ended its own direction: this one can go on, as after a
    // half-close.
    assert!(!ours.stop_signal().is_stopped());
    ours.send_bytes(b"still going").unwrap();
}
