//! `Hello.reconnect_grace` (D § 7): the client names how long the server
//! keeps its session, and a `Hello` that grows in a later build is still
//! refused by name on a build mismatch (D § 2.5).

use fe_remote_proto::testing::{self, RawPeer};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    BUILD, Config, HandshakeError, Hello, Kind, Link, Mux, PROTOCOL, Refused, body, chan,
};
use std::thread;

#[test]
fn the_hello_carries_the_configs_reconnect_grace() {
    for grace in [Some(25), None] {
        let (ours, theirs) = Link::pipe().unwrap();
        let server = thread::spawn(move || RawPeer::new(theirs).welcome(BUILD, INITIAL_WINDOW));
        let config = Config {
            reconnect_grace: grace,
            heartbeat: None,
            ..Config::default()
        };
        let (mux, _) = Mux::client(ours, config, testing::location(), None).unwrap();
        let hello = server.join().unwrap();
        assert_eq!(hello.reconnect_grace, grace);
        drop(mux);
    }
}

#[test]
fn a_longer_hello_from_another_build_is_refused() {
    let (ours, theirs) = Link::pipe().unwrap();
    let server =
        thread::spawn(move || Mux::server(theirs, Config::default(), testing::accept_any).err());
    let mut raw = RawPeer::new(ours);
    let hello = Hello {
        protocol: PROTOCOL,
        build: "9.9.9+later".into(),
        window: INITIAL_WINDOW,
        resume: None,
        location: testing::location(),
        reconnect_grace: Some(5),
    };
    // A later build's Hello: ours with a field after it.
    let mut longer = postcard::to_stdvec(&hello).unwrap();
    longer.extend_from_slice(&[1, 2, 3, 4]);
    raw.send_raw(Kind::Hello, chan::CONTROL, 0, &longer);
    let (h, b) = raw.recv().expect("no answer to the Hello");
    assert_eq!(h.kind, Kind::Refused, "{h:?}");
    let reason = body::<Refused>(&h, &b).unwrap().reason;
    assert_eq!(
        reason,
        format!(
            "client protocol {PROTOCOL} build \"9.9.9+later\", server protocol {PROTOCOL} build {BUILD:?}"
        )
    );
    let err = server.join().unwrap().expect("the server took the Hello");
    assert!(matches!(err, HandshakeError::Refused(_)), "{err}");
}
