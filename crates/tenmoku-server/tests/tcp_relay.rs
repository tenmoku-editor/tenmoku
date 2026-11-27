//! `Open{Tcp}` (D § 8, § 2.4): a session in this process connects to a
//! port on the host's loopback, hands the client a channel of its own, and
//! relays it both ways until either side closes or the link is lost.

#![cfg(unix)]

mod common;

use common::client_config;
use fe_remote_proto::{
    ControlOp, Event, IoError, IoKind, Mux, OpenTarget, Opened, Status, Stream, chan,
};
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::thread;
use tenmoku_server::{Config, serve, socket_link};

/// A session served in this process, and the end of its link to cut.
struct Session {
    client: Mux,
    cut: UnixStream,
}

fn session() -> Session {
    let (client, server) = UnixStream::pair().unwrap();
    let server = socket_link(server).unwrap();
    thread::spawn(move || serve(server, Config::default()));
    let cut = client.try_clone().unwrap();
    let (client, _) =
        common::handshake(socket_link(client).unwrap(), client_config(), None).unwrap();
    Session { client, cut }
}

/// A program on the host listening on a loopback port.
fn listening() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// `Open{Tcp{host, port}}`: the stream on the channel it made, or the
/// host's error.
fn open(client: &Mux, host: &str, port: u16) -> Result<Stream, IoError> {
    let op = ControlOp::Open(OpenTarget::Tcp {
        host: host.into(),
        port,
    });
    let mut reply = client.request(chan::CONTROL, &op).unwrap();
    let opened: Opened = match reply.recv() {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        Some(Event::End(Status::Error(e))) => return Err(e),
        other => panic!("the Open got {other:?}"),
    };
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    Ok(client.stream(opened.chan).unwrap())
}

/// The bytes the stream delivers up to `n` of them, then its End if it
/// comes first.
fn take(stream: &mut Stream, n: usize) -> (Vec<u8>, Option<Status>) {
    let mut got = Vec::new();
    while got.len() < n {
        match stream.recv() {
            Some(Event::Data(bytes)) => got.extend(bytes),
            Some(Event::End(status)) => return (got, Some(status)),
            None => return (got, None),
        }
    }
    (got, None)
}

/// What the stream delivers until its End, and the End.
fn drain(stream: &mut Stream) -> (Vec<u8>, Option<Status>) {
    take(stream, usize::MAX)
}

/// Reads until EOF or an error, and says which bytes came first.
fn read_to_close(tcp: &mut TcpStream) -> Vec<u8> {
    let mut got = Vec::new();
    let mut buf = [0; 4096];
    loop {
        match tcp.read(&mut buf) {
            Ok(0) => return got,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => {
                assert!(
                    matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe),
                    "{e}"
                );
                return got;
            }
        }
    }
}

#[test]
fn an_open_relays_both_ways_to_the_hosts_loopback_port() {
    let s = session();
    let (listener, port) = listening();
    let mut stream = open(&s.client, "127.0.0.1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();

    stream.send_bytes(b"GET / HTTP/1.0\r\n\r\n").unwrap();
    let mut request = [0; 18];
    app.read_exact(&mut request).unwrap();
    assert_eq!(&request, b"GET / HTTP/1.0\r\n\r\n");

    // More than a chunk, so the reply crosses as several frames.
    let reply: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    app.write_all(&reply).unwrap();
    let (got, end) = take(&mut stream, reply.len());
    assert_eq!(end, None);
    assert!(got == reply, "{} of {} bytes", got.len(), reply.len());
}

#[test]
fn each_connection_gets_a_channel_of_its_own() {
    let s = session();
    let (listener, port) = listening();
    let first = open(&s.client, "127.0.0.1", port).unwrap();
    let second = open(&s.client, "127.0.0.1", port).unwrap();
    assert!(first.chan() >= chan::FIRST_DYNAMIC, "{}", first.chan());
    assert_ne!(first.chan(), second.chan());

    let (mut a, _) = listener.accept().unwrap();
    let (mut b, _) = listener.accept().unwrap();
    first.send_bytes(b"one").unwrap();
    second.send_bytes(b"two").unwrap();
    let mut got = [[0; 3]; 2];
    a.read_exact(&mut got[0]).unwrap();
    b.read_exact(&mut got[1]).unwrap();
    assert_eq!(got, [*b"one", *b"two"]);
}

#[test]
fn the_client_closing_its_side_closes_the_hosts_connection() {
    let s = session();
    let (listener, port) = listening();
    let stream = open(&s.client, "127.0.0.1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();
    // A dropped stream cancels the channel: the connection drops.
    drop(stream);
    assert_eq!(read_to_close(&mut app), b"");
}

#[test]
fn a_half_close_from_the_client_still_lets_the_reply_through() {
    let s = session();
    let (listener, port) = listening();
    let mut stream = open(&s.client, "127.0.0.1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();
    stream.send_bytes(b"question").unwrap();
    stream.end(Status::Ok).unwrap();
    assert_eq!(read_to_close(&mut app), b"question");

    app.write_all(b"answer").unwrap();
    drop(app);
    assert_eq!(drain(&mut stream), (b"answer".to_vec(), Some(Status::Ok)));
}

#[test]
fn the_host_closing_its_side_ends_the_channel() {
    let s = session();
    let (listener, port) = listening();
    let mut stream = open(&s.client, "127.0.0.1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();
    app.write_all(b"last words").unwrap();
    app.shutdown(Shutdown::Both).unwrap();
    drop(app);
    assert_eq!(
        drain(&mut stream),
        (b"last words".to_vec(), Some(Status::Ok))
    );
}

#[test]
fn a_lost_link_drops_the_hosts_connections() {
    let s = session();
    let (listener, port) = listening();
    let _stream = open(&s.client, "127.0.0.1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();
    s.cut.shutdown(Shutdown::Both).unwrap();
    assert_eq!(read_to_close(&mut app), b"");
}

#[test]
fn an_open_to_a_port_nothing_listens_on_fails_with_the_hosts_error() {
    let s = session();
    let (listener, port) = listening();
    drop(listener);
    let Err(e) = open(&s.client, "127.0.0.1", port) else {
        panic!("a closed port opened");
    };
    assert!(
        e.message.contains(&format!("127.0.0.1:{port}")),
        "{}",
        e.message
    );
}

#[test]
fn an_open_to_anything_but_loopback_is_refused() {
    let s = session();
    for host in ["localhost", "10.0.0.1", "0.0.0.0", "example.com"] {
        let Err(e) = open(&s.client, host, 80) else {
            panic!("{host} opened");
        };
        assert_eq!(e.kind, IoKind::Unsupported, "{host}: {}", e.message);
        assert!(e.message.contains(&format!("{host}:80")), "{}", e.message);
    }
}

#[test]
fn an_open_to_ipv6_loopback_is_relayed() {
    let Ok(listener) = TcpListener::bind("[::1]:0") else {
        // No IPv6 loopback on this machine: nothing to reach.
        return;
    };
    let port = listener.local_addr().unwrap().port();
    let s = session();
    let stream = open(&s.client, "::1", port).unwrap();
    let (mut app, _) = listener.accept().unwrap();
    stream.send_bytes(b"six").unwrap();
    let mut got = [0; 3];
    app.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"six");
}
