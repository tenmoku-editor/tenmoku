//! A [`relay`] closed on this side ends its direction `Cancelled`, however
//! its own socket shutdown surfaces on the reading thread: data that reaches
//! a socket shut both ways is answered with a reset, which a read can return
//! before it sees the EOF.

#![cfg(unix)]

use fe_remote_proto::testing;
use fe_remote_proto::{Config, Event, Link, Mux, Status, Stream, chan, relay};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

/// Enough closes that a reset reported as the program's own error shows:
/// each is a race the relay's reader loses only sometimes.
const CLOSES: u16 = 400;

fn quiet() -> Config {
    Config {
        heartbeat: None,
        // The reader is held by its socket, not by credit.
        window: 16 << 20,
        ..Config::default()
    }
}

fn pair() -> (Mux, Mux) {
    let (ours, theirs) = Link::pipe().unwrap();
    let server =
        thread::spawn(move || Mux::server(theirs, quiet(), testing::accept_any).unwrap().0);
    let (client, _) = Mux::client(ours, quiet(), testing::location(), None).unwrap();
    (client, server.join().unwrap())
}

/// What the far end of the channel hears last, past the data sent.
fn last_word(far: &mut Stream) -> Status {
    loop {
        match far.recv() {
            Some(Event::Data(_)) => {}
            Some(Event::End(status)) => return status,
            None => panic!("the channel closed without an end"),
        }
    }
}

#[test]
fn closing_a_relay_whose_program_is_still_writing_ends_cancelled() {
    let (client, server) = pair();
    let server = Arc::new(server);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    for i in 0..CLOSES {
        let chan = chan::FIRST_DYNAMIC + i;
        let mut program = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (accepted, _) = listener.accept().unwrap();
        let mut far = server.stream(chan).unwrap();
        let relay = relay(client.stream(chan).unwrap(), accepted).unwrap();
        // The far end is done sending, so the relay's cancel says nothing
        // and its own end is all the far end hears.
        far.end(Status::Ok).unwrap();
        assert_eq!(program.read(&mut [0]).unwrap(), 0);
        let writing = thread::spawn(move || while program.write_all(&[7; 512]).is_ok() {});
        assert!(matches!(far.recv(), Some(Event::Data(_))));

        relay.close();
        assert_eq!(last_word(&mut far), Status::Cancelled, "close {i}");
        relay.wait();
        writing.join().unwrap();
    }
}
