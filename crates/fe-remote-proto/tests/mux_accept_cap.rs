//! Requests from the peer that wait to be accepted are held to a count and
//! to a total of bytes: past either, the link is lost (security review 2,
//! R2).

use fe_remote_proto::testing::{self, RawPeer};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{
    BUILD, Config, FsOp, Kind, Link, Lost, Mux, PathBytes, SERVER_ORIGINATED, chan,
};
use std::thread;

/// A client that lets `accept_cap` requests wait, and the raw server it
/// handshook with.
fn raw_server(accept_cap: usize) -> (Mux, RawPeer) {
    let (ours, theirs) = Link::pipe().unwrap();
    let raw = thread::spawn(move || {
        let mut raw = RawPeer::new(theirs);
        raw.welcome(BUILD, INITIAL_WINDOW);
        raw
    });
    let config = Config {
        accept_cap,
        heartbeat: None,
        ..Config::default()
    };
    let (client, _) = Mux::client(ours, config, testing::location(), None).unwrap();
    (client, raw.join().unwrap())
}

/// A request with a body of `path_len` bytes and a little over.
fn request(raw: &mut RawPeer, n: u32, path_len: usize) {
    let op = FsOp::Stat {
        path: PathBytes(vec![b'p'; path_len]),
    };
    raw.send(Kind::Request, chan::FS, SERVER_ORIGINATED | n, &op);
}

fn lost_over(mux: &Mux, what: &str) {
    match mux.wait_lost() {
        Lost::Protocol(why) => assert!(why.contains(what), "{why}"),
        lost => panic!("not a protocol error: {lost}"),
    }
}

#[test]
fn a_client_that_takes_no_requests_loses_the_link_over_the_first() {
    let (client, mut raw) = raw_server(0);
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    request(&mut raw, 1, 1);
    lost_over(&client, "past the 0 allowed to wait");
    assert!(client.accept().is_none());
}

#[test]
fn requests_queue_up_to_the_cap_and_one_more_loses_the_link() {
    const CAP: usize = 64;
    let (client, mut raw) = raw_server(CAP);
    for n in 0..CAP as u32 {
        request(&mut raw, n, 1);
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    // One accepted makes room for one more: the cap is on those waiting.
    let taken = client.accept().unwrap();
    assert_eq!(taken.header.id, SERVER_ORIGINATED);
    request(&mut raw, 100, 1);
    raw.barrier(2);
    assert_eq!(client.lost(), None);
    request(&mut raw, 101, 1);
    lost_over(&client, "past the 64 allowed to wait");
    assert!(client.accept().is_none());
}

#[test]
fn requests_waiting_past_the_bytes_allowed_lose_the_link() {
    const PATH: usize = 1 << 19;
    let (client, mut raw) = raw_server(Mux::ACCEPT_CAP);
    let fits = (Mux::ACCEPT_BYTES / (PATH + 16)) as u32;
    for n in 0..fits {
        request(&mut raw, n, PATH);
    }
    raw.barrier(1);
    assert_eq!(client.lost(), None);
    // The bytes of one accepted make room for one more.
    drop(client.accept().unwrap());
    request(&mut raw, 100, PATH);
    raw.barrier(2);
    assert_eq!(client.lost(), None);
    request(&mut raw, 101, PATH);
    lost_over(&client, "past the 8388608 bytes allowed to wait");
}

#[test]
fn a_server_holds_its_client_to_the_cap_too() {
    let (ours, theirs) = Link::pipe().unwrap();
    let server = thread::spawn(move || {
        let config = Config {
            accept_cap: 2,
            heartbeat: None,
            ..Config::default()
        };
        Mux::server(theirs, config, testing::accept_any).unwrap().0
    });
    let mut raw = RawPeer::new(ours);
    raw.hello(BUILD, INITIAL_WINDOW);
    let server = server.join().unwrap();
    let op = FsOp::Stat {
        path: PathBytes(b"p".to_vec()),
    };
    for n in 1..=3 {
        raw.send(Kind::Request, chan::FS, n, &op);
    }
    lost_over(&server, "past the 2 allowed to wait");
}
