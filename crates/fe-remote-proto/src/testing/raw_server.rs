//! A client mux against a raw server, and the check that it lost its link.

use super::{RawPeer, location};
use crate::{BUILD, Config, Link, Lost, Mux};
use std::thread;

/// A client with `config`, and the raw server it handshook with, which
/// granted it `window`.
pub fn raw_server(config: Config, window: u32) -> (Mux, RawPeer) {
    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        raw.welcome(BUILD, window);
        raw
    });
    let (client, _) = Mux::client(ours, config, location(), None).unwrap();
    (client, raw.join().unwrap())
}

/// Waits for `mux` to lose its link to a protocol error that says `what`.
pub fn lost_over(mux: &Mux, what: &str) {
    match mux.wait_lost() {
        Lost::Protocol(why) => assert!(why.contains(what), "{why}"),
        lost => panic!("not a protocol error: {lost}"),
    }
}
