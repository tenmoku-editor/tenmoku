//! `Forwards` (D § 8, § 2.4; design § 6): through the protocol, not
//! `ssh -L`, to a tenmoku-server session in this process. A forward listens
//! on 127.0.0.1 here, at the port asked for or the next free one, and
//! relays each connection over a bulk `Open{Tcp}` channel to the host's
//! loopback port. Its listener outlives a dropped link, and goes on a
//! disconnect, a stop or the window's close; `remote.ports` come back on
//! every connect.
//!
//! Host and client are one machine here, so a host port is always in use
//! locally too: a forward of the same port moves to the next free one.

#![cfg(unix)]

mod common;

use common::Served;

use fe_remote_client::{Conn, Connection, Forward, ForwardSource, Forwards, PortSpec};
use fe_remote_proto::clock::{Clock, ManualClock};
use fe_remote_proto::heartbeat::HEARTBEAT;
use fe_remote_proto::testing;
use fe_remote_proto::window::{INITIAL_WINDOW, MIN_WINDOW};
use fe_remote_proto::{
    CHUNK, Config as MuxConfig, ControlOp, Event, Incoming, IoError, Link, Lost, Mux, OpenTarget,
    Opened, Status, Stream, chan,
};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tenmoku_server::Hosts;

/// How long [`eventually`] waits: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

fn serve(config: MuxConfig) -> Served {
    Served::with(Hosts::local(), config, |link| link)
}

fn quiet() -> MuxConfig {
    MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    }
}

fn served() -> Served {
    serve(quiet())
}

/// A program on the host listening on a loopback port.
fn host_app() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// `host_port` forwarded to a local port that's free, so nothing probes
/// the host's program, which holds the same port here.
fn mapped(host_port: u16) -> PortSpec {
    PortSpec {
        host: host_port,
        local: free_port(),
    }
}

/// A port nothing listens on here now, and no other test is given.
fn free_port() -> u16 {
    loop {
        let port = reserve(1);
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

/// The first of `n` adjacent ports that are this caller's alone, among the
/// tests of this process and of any running beside it. A port the system
/// picks (`:0`) isn't: once let go for a forward to listen on, it can be
/// picked again, by another test or as a connection's own port. So these sit
/// below 32768, outside the ephemeral ranges of Linux (32768-60999) and
/// macOS (49152-65535), in blocks a process claims by holding the first
/// port of each until it exits.
fn reserve(n: u16) -> u16 {
    const BASE: u16 = 20_000;
    const BLOCK: u16 = 100;
    const BLOCKS: u16 = 80;
    struct Claimed {
        held: Vec<TcpListener>,
        next: u16,
        end: u16,
    }
    static CLAIMED: Mutex<Claimed> = Mutex::new(Claimed {
        held: Vec::new(),
        next: 0,
        end: 0,
    });
    let mut claimed = CLAIMED.lock().unwrap_or_else(|e| e.into_inner());
    if claimed.end - claimed.next < n {
        // Processes started together look from different places.
        let from = (std::process::id() % u32::from(BLOCKS)) as u16;
        let (first, listener) = (0..BLOCKS)
            .find_map(|i| {
                let first = BASE + (from + i) % BLOCKS * BLOCK;
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, first)).ok()?;
                Some((first, listener))
            })
            .expect("a block of ports to claim");
        claimed.held.push(listener);
        claimed.next = first + 1;
        claimed.end = first + BLOCK;
    }
    let port = claimed.next;
    claimed.next += n;
    port
}

/// Cuts the link, and waits until the client has seen it go.
fn cut(served_cut: &UnixStream, conn: &Conn) {
    let connection = conn.current().unwrap();
    served_cut.shutdown(Shutdown::Both).unwrap();
    connection.mux().wait_lost();
}

/// Reads until EOF or a reset: the connection has closed.
fn read_to_close(tcp: &mut TcpStream) -> Vec<u8> {
    // A connection left open fails the test rather than hanging it.
    tcp.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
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

/// A connection through `forward`, and the host app's end of it, with a
/// byte each way so the relay is known to be up.
fn connect(forward: &Forward, app: &TcpListener) -> (TcpStream, TcpStream) {
    let mut local = TcpStream::connect(forward.local).unwrap();
    local.write_all(b"?").unwrap();
    let mut remote = loop {
        let (mut remote, _) = app.accept().unwrap();
        remote.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
        // Others reach the program's port too: off Linux, a forward of a
        // port it holds here probes it first, sending nothing, and another
        // test process may still take the port for one of its own (an HTTP
        // client's request).
        let mut b = [0];
        if remote.read(&mut b).is_ok_and(|n| n == 1) && &b == b"?" {
            break remote;
        }
    };
    remote.set_read_timeout(None).unwrap();
    remote.write_all(b"!").unwrap();
    // An answer that never comes fails the test rather than hanging it.
    local.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    let mut b = [0];
    local.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"!");
    local.set_read_timeout(None).unwrap();
    (local, remote)
}

/// Nothing listens on `forward`'s local address any more.
fn refused(forward: &Forward) {
    let e = TcpStream::connect(forward.local).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::ConnectionRefused, "{forward:?}");
}

/// Waits for `seen` to hold, which something on another thread makes so.
fn eventually(what: &str, mut seen: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !seen() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::yield_now();
    }
}

#[test]
fn a_forward_listens_on_loopback_at_the_port_asked_for_when_its_free() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (_app, host_port) = host_app();
    let local = free_port();
    let forward = forwards
        .forward(PortSpec {
            host: host_port,
            local,
        })
        .unwrap();
    assert_eq!(forward.local.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(forward.local.port(), local);
    assert!(!forward.moved());
    assert_eq!(forward.source, ForwardSource::Added);
    assert_eq!(forwards.list(), [forward]);
}

#[test]
fn a_port_in_use_here_moves_to_the_next_free_one_and_says_so() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (_app, host_port) = host_app();
    let forward = forwards.forward(PortSpec::same(host_port)).unwrap();
    assert_eq!(forward.host_port, host_port);
    assert_eq!(forward.requested, host_port);
    assert!(forward.moved(), "{forward:?}");
    assert!(forward.local.port() > host_port, "{forward:?}");
    assert_eq!(forward.local.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
}

#[test]
fn a_connection_is_relayed_both_ways_to_the_hosts_port() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, mut remote) = connect(&forward, &app);

    // Over a chunk each way, so each crosses as several frames.
    let up: Vec<u8> = (0..150_000u32).map(|i| (i % 253) as u8).collect();
    let down: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let writing = {
        let up = up.clone();
        let mut local = local.try_clone().unwrap();
        thread::spawn(move || local.write_all(&up).unwrap())
    };
    let mut got = vec![0; up.len()];
    remote.read_exact(&mut got).unwrap();
    assert!(got == up);
    writing.join().unwrap();
    remote.write_all(&down).unwrap();
    let mut got = vec![0; down.len()];
    local.read_exact(&mut got).unwrap();
    assert!(got == down);
}

#[test]
fn each_connection_opens_a_channel_of_its_own() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let _a = connect(&forward, &app);
    let _b = connect(&forward, &app);
    eventually("two connections", || {
        forwards.connections(host_port).len() == 2
    });
    let chans = forwards.connections(host_port);
    assert_ne!(chans[0], chans[1]);
    assert!(chans.iter().all(|&c| c >= chan::FIRST_DYNAMIC), "{chans:?}");
}

#[test]
fn a_connections_channel_is_sized_as_bulk() {
    let clock = ManualClock::new();
    let s = serve(MuxConfig {
        heartbeat: Some(HEARTBEAT),
        clock: Clock::Manual(clock.clone()),
        ..MuxConfig::default()
    });
    let conn = Conn::new(s.connection);
    let forwards = Forwards::new(conn.clone(), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, mut remote) = connect(&forward, &app);
    eventually("the connection", || {
        !forwards.connections(host_port).is_empty()
    });
    let chan = forwards.connections(host_port)[0];
    let connection = conn.current().unwrap();
    let mux = connection.mux();
    assert_eq!(mux.window(chan), INITIAL_WINDOW);

    // A ping and its pong give the round trip; data between two beats
    // gives the rate; the next beat sizes a bulk channel from them. This
    // link's few bytes over a heartbeat size it at the floor, where any
    // other channel keeps the initial window.
    clock.advance(HEARTBEAT);
    eventually("a pong", || mux.rtt().is_some());
    remote.write_all(&[7; 1000]).unwrap();
    local.read_exact(&mut [0; 1000]).unwrap();
    clock.advance(HEARTBEAT);
    eventually("the bulk window", || mux.window(chan) == MIN_WINDOW);
    assert_eq!(mux.window(chan::FS), INITIAL_WINDOW);
}

#[test]
fn closing_the_local_side_closes_the_hosts_connection() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, mut remote) = connect(&forward, &app);
    local.write_all(b"bye").unwrap();
    drop(local);
    assert_eq!(read_to_close(&mut remote), b"bye");
    // The host's program closes on the EOF, as servers do, and with both
    // directions done the channel ends.
    drop(remote);
    eventually("the channel ends", || {
        forwards.connections(host_port).is_empty()
    });
}

#[test]
fn closing_the_hosts_side_closes_the_local_connection() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, mut remote) = connect(&forward, &app);
    remote.write_all(b"done").unwrap();
    drop(remote);
    assert_eq!(read_to_close(&mut local), b"done");
    drop(local);
    eventually("the channel ends", || {
        forwards.connections(host_port).is_empty()
    });
}

#[test]
fn a_dropped_link_drops_the_connections_and_keeps_the_listener() {
    let s = served();
    let conn = Conn::new(s.connection);
    let forwards = Forwards::new(conn.clone(), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, mut remote) = connect(&forward, &app);

    cut(&s.cut, &conn);
    assert_eq!(read_to_close(&mut local), b"");
    assert_eq!(read_to_close(&mut remote), b"");
    assert_eq!(forwards.list(), std::slice::from_ref(&forward));
    // Still listening: a connection while the link is down is taken and
    // closed.
    let mut waiting = TcpStream::connect(forward.local).unwrap();
    assert_eq!(read_to_close(&mut waiting), b"");

    conn.reconnected(served().connection);
    let (mut local, mut remote) = connect(&forward, &app);
    local.write_all(b"back").unwrap();
    let mut got = [0; 4];
    remote.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"back");
}

#[test]
fn a_disconnect_removes_every_listener_and_connection() {
    let s = served();
    let conn = Conn::new(s.connection);
    let (app, host_port) = host_app();
    let (_other, other_port) = host_app();
    let forwards = Forwards::new(conn.clone(), vec![mapped(other_port)]);
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let settings = forwards.list()[0].clone();
    let (mut local, _remote) = connect(&forward, &app);

    conn.disconnected();
    assert_eq!(forwards.list(), []);
    refused(&forward);
    refused(&settings);
    assert_eq!(read_to_close(&mut local), b"");
    assert!(forwards.forward(PortSpec::same(host_port)).is_err());
}

#[test]
fn closing_the_window_removes_every_listener_and_connection() {
    let s = served();
    let (app, host_port) = host_app();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, _remote) = connect(&forward, &app);
    drop(forwards);
    refused(&forward);
    assert_eq!(read_to_close(&mut local), b"");
}

#[test]
fn stopping_a_forward_removes_its_listener_and_connections_only() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let (other_app, other_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let other = forwards.forward(mapped(other_port)).unwrap();
    let (mut local, _remote) = connect(&forward, &app);

    assert!(forwards.stop(host_port));
    assert!(!forwards.stop(host_port));
    refused(&forward);
    assert_eq!(read_to_close(&mut local), b"");
    assert_eq!(forwards.list(), std::slice::from_ref(&other));
    let _still = connect(&other, &other_app);
}

#[test]
fn forwarding_a_port_forwarded_already_keeps_the_forward() {
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (_app, host_port) = host_app();
    let forward = forwards.forward(PortSpec::same(host_port)).unwrap();
    let again = forwards
        .forward(PortSpec {
            host: host_port,
            local: free_port(),
        })
        .unwrap();
    assert_eq!(again, forward);
    assert_eq!(forwards.list().len(), 1);
}

#[test]
fn remote_ports_are_forwarded_on_every_connect() {
    let s = served();
    let conn = Conn::new(s.connection);
    let local = free_port();
    let (same_app, same) = host_app();
    let (mapped_app, mapped) = host_app();
    let settings = vec![
        same.to_string().parse().unwrap(),
        format!("{mapped}:{local}").parse().unwrap(),
    ];
    let forwards = Forwards::new(conn.clone(), settings);
    let first = forwards.list();
    assert_eq!(first.len(), 2, "{:?}", forwards.unbound());
    assert!(first.iter().all(|f| f.source == ForwardSource::Settings));
    assert_eq!(first[0].host_port, same);
    assert_eq!((first[1].host_port, first[1].local.port()), (mapped, local));
    forwards.forward(PortSpec::same(free_port())).unwrap();

    conn.disconnected();
    assert_eq!(forwards.list(), []);
    conn.reconnected(served().connection);
    let again = forwards.list();
    // The settings come back; what was added doesn't.
    assert_eq!(again.len(), 2, "{again:?}");
    assert!(again.iter().all(|f| f.source == ForwardSource::Settings));
    assert_eq!(
        (
            again[0].host_port,
            again[1].host_port,
            again[1].local.port()
        ),
        (same, mapped, local)
    );
    let _a = connect(&again[0], &same_app);
    let _b = connect(&again[1], &mapped_app);
}

#[test]
fn a_remote_port_that_cant_listen_is_reported_and_retried_on_the_next_connection() {
    // One run of this at a time, among processes too: between letting the
    // last port go and the retry, another run would take it. Held by a port
    // of its own, below [`reserve`]'s blocks.
    let mut turn = None;
    eventually("this run's turn at the last port", || {
        turn = TcpListener::bind((Ipv4Addr::LOCALHOST, 19_999)).ok();
        turn.is_some()
    });
    // The last port: there's no next one to move to. Held here, by this
    // test or by something else.
    let held = TcpListener::bind("127.0.0.1:65535");
    let (app, host_port) = host_app();
    let s = served();
    let conn = Conn::new(s.connection);
    let spec = PortSpec {
        host: host_port,
        local: 65535,
    };
    let forwards = Forwards::new(conn.clone(), vec![spec]);
    assert_eq!(forwards.list(), []);
    let unbound = forwards.unbound();
    assert_eq!(unbound.len(), 1);
    assert_eq!(unbound[0].spec, spec);

    let Ok(held) = held else {
        // Something else holds it: it can't be freed for the retry.
        return;
    };
    drop(held);
    // A dropped link and the next connection, with no disconnect between.
    cut(&s.cut, &conn);
    conn.reconnected(served().connection);
    let again = forwards.list();
    assert_eq!(again.len(), 1, "{:?}", forwards.unbound());
    assert_eq!(again[0].local.port(), 65535);
    assert_eq!(forwards.unbound(), []);
    let _relayed = connect(&again[0], &app);
}

#[test]
fn port_specs_parse_as_remote_ports_writes_them() {
    assert_eq!("3000".parse(), Ok(PortSpec::same(3000)));
    assert_eq!(
        "5432:15432".parse(),
        Ok(PortSpec {
            host: 5432,
            local: 15432
        })
    );
    assert_eq!(PortSpec::from(3000), PortSpec::same(3000));
    for bad in [
        "", "0", "65536", "+80", "080", " 80", "80:", ":80", "1:2:3", "0:80",
    ] {
        assert!(bad.parse::<PortSpec>().is_err(), "{bad:?}");
    }
    for text in ["3000", "5432:15432"] {
        assert_eq!(text.parse::<PortSpec>().unwrap().to_string(), text);
    }
}

#[test]
fn a_port_a_program_holds_on_every_address_counts_as_in_use() {
    let wildcard = TcpListener::bind("0.0.0.0:0").unwrap();
    let taken = wildcard.local_addr().unwrap().port();
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (_app, host_port) = host_app();
    let forward = forwards
        .forward(PortSpec {
            host: host_port,
            local: taken,
        })
        .unwrap();
    assert!(forward.moved(), "{forward:?}");
    assert_ne!(forward.local.port(), taken);
}

#[test]
fn a_port_a_program_holds_on_ipv6_loopback_counts_as_in_use() {
    let Ok(v6) = TcpListener::bind("[::1]:0") else {
        // No IPv6 loopback here: nothing can hold a port on it.
        return;
    };
    let taken = v6.local_addr().unwrap().port();
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (_app, host_port) = host_app();
    let forward = forwards
        .forward(PortSpec {
            host: host_port,
            local: taken,
        })
        .unwrap();
    assert!(forward.moved(), "{forward:?}");
    assert_ne!(forward.local.port(), taken);
}

#[test]
fn the_next_free_port_is_found_past_a_long_run_in_use() {
    const RUN: u16 = 80;
    // Below the systems' ephemeral ranges and past [`reserve`]'s blocks, so
    // no other test's port lands in the run.
    let (base, _run) = (28_000..30_000u16)
        .step_by(usize::from(RUN) + 17)
        .find_map(|base| {
            let run: Option<Vec<TcpListener>> = (base..base + RUN)
                .map(|p| TcpListener::bind((Ipv4Addr::LOCALHOST, p)).ok())
                .collect();
            Some((base, run?))
        })
        .expect("a run of free ports to hold");
    let s = served();
    let forwards = Forwards::new(Conn::new(s.connection), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards
        .forward(PortSpec {
            host: host_port,
            local: base,
        })
        .unwrap();
    assert!(forward.local.port() >= base + RUN, "{forward:?}");
    let _relayed = connect(&forward, &app);
}

#[test]
fn a_lost_link_after_a_half_close_still_ends_the_connection() {
    let s = served();
    let conn = Conn::new(s.connection);
    let forwards = Forwards::new(conn.clone(), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (mut local, remote) = connect(&forward, &app);
    // The host's program is done sending: the local program reads EOF,
    // and its own sending side stays open, idle.
    remote.shutdown(Shutdown::Write).unwrap();
    assert_eq!(read_to_close(&mut local), b"");

    cut(&s.cut, &conn);
    eventually("the relay ends", || {
        forwards.connections(host_port).is_empty()
    });
}

#[test]
fn a_lost_link_while_the_local_program_isnt_reading_ends_the_connection() {
    // A window far past what a local socket's buffers hold, so what
    // reaches this side is more than the relay can write to a program
    // that reads nothing: its write blocks.
    let s = serve(MuxConfig {
        window: 64 << 20,
        ..quiet()
    });
    let conn = Conn::new(s.connection);
    let forwards = Forwards::new(conn.clone(), Vec::new());
    let (app, host_port) = host_app();
    let forward = forwards.forward(mapped(host_port)).unwrap();
    let (_local, remote) = connect(&forward, &app);
    // Past the host's socket buffers (a few MiB) and the local ones: the
    // rest is in the channel's window, on this side.
    let written = Arc::new(AtomicUsize::new(0));
    {
        let (mut remote, written) = (remote.try_clone().unwrap(), written.clone());
        thread::spawn(move || {
            while remote.write_all(&[7; 64 * 1024]).is_ok() {
                written.fetch_add(64 * 1024, Ordering::SeqCst);
            }
        });
    }
    eventually("24 MiB sent", || written.load(Ordering::SeqCst) >= 24 << 20);

    cut(&s.cut, &conn);
    eventually("the relay ends", || {
        forwards.connections(host_port).is_empty()
    });
}

/// A server that takes the handshake and holds each `Open` unanswered,
/// handing it to the test, with the server's mux to answer it on.
fn withholding() -> (Connection, Arc<Mux>, mpsc::Receiver<Incoming>) {
    let (ours, theirs) = Link::pipe().unwrap();
    let (opens, held) = mpsc::channel();
    let (server_tx, server_rx) = mpsc::channel();
    thread::spawn(move || {
        let (mux, _) = Mux::server(theirs, quiet(), testing::accept_any).unwrap();
        let mux = Arc::new(mux);
        server_tx.send(mux.clone()).unwrap();
        while let Some(incoming) = mux.accept() {
            if opens.send(incoming).is_err() {
                return;
            }
        }
    });
    let (mux, welcome) = Mux::client(ours, quiet(), testing::location(), None).unwrap();
    (
        Connection::over(mux, welcome),
        server_rx.recv().unwrap(),
        held,
    )
}

/// A connection whose `Open` the host holds unanswered, then `teardown`:
/// the local connection closes at once. The `Open` isn't cancelled (a
/// cancel could drop an `Opened` already queued, leaving the host relaying
/// a channel the client never learns of): when the host answers it after
/// all, the client closes the channel it names. A disconnect closes the
/// link instead, which ends them all.
fn a_connection_still_opening_goes_with(teardown: impl FnOnce(&mut Option<Forwards>, &Conn)) {
    let (connection, server, held) = withholding();
    let conn = Conn::new(connection);
    let mut forwards = Some(Forwards::new(conn.clone(), Vec::new()));
    let forward = forwards.as_ref().unwrap().forward(mapped(9)).unwrap();
    let mut local = TcpStream::connect(forward.local).unwrap();
    let open = held.recv().unwrap();
    assert!(matches!(
        open.op::<ControlOp>(),
        Ok(ControlOp::Open(OpenTarget::Tcp { port: 9, .. }))
    ));
    // At least one, not exactly one: a stray loopback connection from
    // elsewhere (another test probing ports) is accepted and held opening too.
    eventually("the connection is opening", || {
        forwards.as_ref().unwrap().opening(9) >= 1
    });

    teardown(&mut forwards, &conn);
    assert_eq!(read_to_close(&mut local), b"");
    refused(&forward);
    if conn.current().is_none() {
        assert_eq!(server.wait_lost(), Lost::Eof);
        return;
    }
    // The host answers after all, on a channel it has claimed.
    let mut announced = server.stream(chan::FIRST_DYNAMIC).unwrap();
    open.stream
        .send(&Opened {
            chan: chan::FIRST_DYNAMIC,
        })
        .unwrap();
    open.stream.end(Status::Ok).unwrap();
    assert_eq!(announced.recv(), Some(Event::End(Status::Ok)));
    eventually("the client cancels the channel", || announced.cancelled());
}

#[test]
fn stopping_a_forward_drops_a_connection_still_opening() {
    a_connection_still_opening_goes_with(|forwards, _| {
        let forwards = forwards.as_ref().unwrap();
        assert!(forwards.stop(9));
        assert_eq!(forwards.opening(9), 0);
    });
}

#[test]
fn a_disconnect_drops_a_connection_still_opening() {
    a_connection_still_opening_goes_with(|forwards, conn| {
        conn.disconnected();
        assert_eq!(forwards.as_ref().unwrap().list(), []);
    });
}

#[test]
fn closing_the_window_drops_a_connection_still_opening() {
    a_connection_still_opening_goes_with(|forwards, _| drop(forwards.take()));
}

/// A connection through a forward of the withholding host's port 9, which
/// the test answers as the host's relay would, and the host's end of its
/// channel.
fn answered(
    forwards: &Forwards,
    server: &Mux,
    held: &mpsc::Receiver<Incoming>,
) -> (TcpStream, Stream) {
    let forward = forwards.forward(mapped(9)).unwrap();
    let local = TcpStream::connect(forward.local).unwrap();
    let open = held.recv().unwrap();
    let host = server.stream(chan::FIRST_DYNAMIC).unwrap();
    open.stream
        .send(&Opened {
            chan: chan::FIRST_DYNAMIC,
        })
        .unwrap();
    open.stream.end(Status::Ok).unwrap();
    eventually("the connection is relayed", || {
        forwards.connections(9) == [chan::FIRST_DYNAMIC]
    });
    (local, host)
}

/// The local program writes until the relay holds more than the host
/// grants: the host reads nothing, so the channel's credit runs out and
/// the relay's send waits for more.
fn short_of_credit(local: &TcpStream, conn: &Conn) {
    let mut writer = local.try_clone().unwrap();
    thread::spawn(move || while writer.write_all(&[7; CHUNK]).is_ok() {});
    let connection = conn.current().unwrap();
    eventually("the channel's credit runs out", || {
        connection.mux().send_credit(chan::FIRST_DYNAMIC) < CHUNK as u64
    });
}

/// What the host's end of the channel hears last, past the data sent.
fn last_word(host: &mut Stream) -> Status {
    loop {
        match host.recv() {
            Some(Event::Data(_)) => {}
            Some(Event::End(status)) => return status,
            None => panic!("the channel closed without an end"),
        }
    }
}

/// The host's program has half-closed its connection and reads nothing,
/// so the relay's send waits for credit, then `teardown`: the client's
/// direction ends `Cancelled` with no credit come back (a cancel says
/// nothing once the host has ended its own), and the host hears it.
fn a_half_closed_connection_short_of_credit_goes_with(
    teardown: impl FnOnce(&mut Option<Forwards>),
) {
    let (connection, server, held) = withholding();
    let conn = Conn::new(connection);
    let mut forwards = Some(Forwards::new(conn.clone(), Vec::new()));
    let (mut local, mut host) = answered(forwards.as_ref().unwrap(), &server, &held);
    host.end(Status::Ok).unwrap();
    assert_eq!(read_to_close(&mut local), b"");
    short_of_credit(&local, &conn);

    teardown(&mut forwards);
    assert_eq!(last_word(&mut host), Status::Cancelled);
}

#[test]
fn stopping_a_forward_ends_a_half_closed_connection_short_of_credit() {
    a_half_closed_connection_short_of_credit_goes_with(|forwards| {
        assert!(forwards.as_ref().unwrap().stop(9));
    });
}

#[test]
fn closing_the_window_ends_a_half_closed_connection_short_of_credit() {
    a_half_closed_connection_short_of_credit_goes_with(|forwards| drop(forwards.take()));
}

#[test]
fn an_error_from_the_host_ends_a_connection_short_of_credit() {
    let (connection, server, held) = withholding();
    let conn = Conn::new(connection);
    let forwards = Forwards::new(conn.clone(), Vec::new());
    let (mut local, mut host) = answered(&forwards, &server, &held);
    short_of_credit(&local, &conn);

    let failed = IoError::from(&io::Error::other("the host's program failed"));
    host.end(Status::Error(failed)).unwrap();
    assert_eq!(read_to_close(&mut local), b"");
    // Without a byte read on the host, so no credit comes back.
    eventually("the relay ends", || forwards.connections(9).is_empty());
    assert_eq!(last_word(&mut host), Status::Cancelled);
}

/// A listener on a port, and the port above it, free now, and the one above
/// that free too, for a fallback to land on. All three are this caller's
/// ([`reserve`]).
fn adjacent_pair() -> (TcpListener, u16) {
    loop {
        let port = reserve(3);
        let bind = |p| TcpListener::bind((Ipv4Addr::LOCALHOST, p));
        let Ok(low) = bind(port) else {
            continue;
        };
        let (Ok(_above), Ok(_fallback)) = (bind(port + 1), bind(port + 2)) else {
            continue;
        };
        return (low, port + 1);
    }
}

#[test]
fn fallback_never_takes_an_explicit_ports_neighbour() {
    for same_first in [true, false] {
        let s = served();
        let conn = Conn::new(s.connection);
        let (_mapped_app, mapped) = host_app();
        // `low` holds the port the first setting asks for, so it falls back
        // to the next one, which the other setting names.
        let (low, local) = adjacent_pair();
        let same = local - 1;
        let named: PortSpec = format!("{mapped}:{local}").parse().unwrap();
        let settings = if same_first {
            vec![PortSpec::same(same), named]
        } else {
            vec![named, PortSpec::same(same)]
        };
        let forwards = Forwards::new(conn, settings.clone());
        let list = forwards.list();
        assert_eq!(list.len(), 2, "{:?}", forwards.unbound());
        let hosts: Vec<u16> = list.iter().map(|f| f.host_port).collect();
        assert_eq!(hosts, settings.iter().map(|p| p.host).collect::<Vec<_>>());
        let got = list.iter().find(|f| f.host_port == mapped).unwrap();
        assert_eq!(got.local.port(), local);
        drop(low);
    }
}

#[test]
fn two_mapped_settings_keep_each_others_ports_in_either_order() {
    for first in [true, false] {
        let s = served();
        let conn = Conn::new(s.connection);
        let (_a_app, a) = host_app();
        let (_b_app, b) = host_app();
        let (low, upper) = adjacent_pair();
        let lower = upper - 1;
        let held: PortSpec = format!("{a}:{lower}").parse().unwrap();
        let wanted: PortSpec = format!("{b}:{upper}").parse().unwrap();
        let settings = if first {
            vec![held, wanted]
        } else {
            vec![wanted, held]
        };
        let forwards = Forwards::new(conn, settings);
        let list = forwards.list();
        assert_eq!(list.len(), 2, "{:?}", forwards.unbound());
        let got = list.iter().find(|f| f.host_port == b).unwrap();
        assert_eq!(got.local.port(), upper);
        drop(low);
    }
}

#[test]
fn a_host_named_twice_in_the_settings_has_one_listener() {
    let s = served();
    let conn = Conn::new(s.connection);
    let (_app, host) = host_app();
    let settings = vec![mapped(host), mapped(host)];
    let forwards = Forwards::new(conn, settings);
    assert_eq!(forwards.list().len(), 1, "{:?}", forwards.unbound());
    assert!(forwards.stop(host));
    assert_eq!(forwards.list(), []);
}
