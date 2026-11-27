//! A disconnect that a reconnect has followed before the forwards are told
//! of either still removes them (F5): the watchers are told with no lock
//! held, so both can come late and read the same, connected, state.

use super::*;
use crate::Connection;
use fe_remote_proto::{Config as MuxConfig, Location, Mux, PathBytes};
use std::os::unix::net::UnixStream;
use std::time::Instant;

/// A session served in this process.
fn served() -> Connection {
    let (client, server) = UnixStream::pair().unwrap();
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, tenmoku_server::Config::default()));
    let config = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "test".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let link = tenmoku_server::socket_link(client).unwrap();
    let (mux, welcome) = Mux::client(link, config, location, None).unwrap();
    Connection::over(mux, welcome)
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn until(what: &str, seen: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !seen() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::yield_now();
    }
}

#[test]
fn a_disconnect_a_reconnect_followed_before_the_forwards_looked_still_removes_them() {
    let conn = Conn::new(served());
    let app = TcpListener::bind("127.0.0.1:0").unwrap();
    let host_port = app.local_addr().unwrap().port();
    let settings = PortSpec {
        host: host_port,
        local: free_port(),
    };
    let forwards = Forwards::new(conn.clone(), vec![settings]);
    let added = forwards
        .forward(PortSpec {
            host: 9,
            local: free_port(),
        })
        .unwrap();
    let next = served();

    // Held, the forwards can't look until both changes are in.
    let held = forwards.shared.lock();
    let disconnecting = {
        let conn = conn.clone();
        thread::spawn(move || conn.disconnected())
    };
    until("the disconnect", || conn.epoch().disconnects == 1);
    let reconnecting = {
        let conn = conn.clone();
        thread::spawn(move || conn.reconnected(next))
    };
    until("the reconnect", || conn.epoch().generation == 1);
    drop(held);
    disconnecting.join().unwrap();
    reconnecting.join().unwrap();

    let after = forwards.list();
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(after[0].source, ForwardSource::Settings);
    let e = TcpStream::connect(added.local).unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::ConnectionRefused);
}
