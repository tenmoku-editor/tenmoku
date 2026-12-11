//! `Mux::notify`: a request whose answer nobody waits for still reaches the
//! peer, and its answer, however long, is credited back as it comes.

use crate::testing::{self, accept_any};
use crate::window::INITIAL_WINDOW;
use crate::{CHUNK, Config, Event, FsData, FsOp, Link, Mux, PathBytes, Status, chan};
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

fn read(path: &[u8]) -> FsOp {
    FsOp::Read {
        path: PathBytes(path.to_vec()),
    }
}

#[test]
fn a_notify_reaches_the_peer() {
    let (client, server) = pair();
    client.notify(chan::FS, &read(b"told")).unwrap();
    let incoming = server.accept().unwrap();
    assert_eq!(incoming.op::<FsOp>().unwrap(), read(b"told"));
}

#[test]
fn a_notifys_answer_is_credited_back_as_it_comes() {
    let (client, server) = pair();
    client.notify(chan::FS, &read(b"told")).unwrap();
    let incoming = server.accept().unwrap();
    // Twice the window: each send waits for the credit the last ones gave
    // back, so this ends only if the client lets them go.
    let chunk = FsData::Bytes(vec![0; CHUNK]);
    for _ in 0..2 * INITIAL_WINDOW as usize / CHUNK {
        incoming.stream.send(&chunk).unwrap();
    }
    incoming.stream.end(Status::Ok).unwrap();
    // The channel still answers a request that's waited for.
    let mut asked = client.request(chan::FS, &read(b"asked")).unwrap();
    let incoming = server.accept().unwrap();
    incoming
        .stream
        .send(&FsData::Bytes(b"asked".to_vec()))
        .unwrap();
    incoming.stream.end(Status::Ok).unwrap();
    let Some(Event::Data(body)) = asked.recv() else {
        panic!("no answer");
    };
    assert_eq!(
        asked.decode::<FsData>(&body).unwrap(),
        FsData::Bytes(b"asked".to_vec())
    );
    assert_eq!(asked.recv(), Some(Event::End(Status::Ok)));
}
