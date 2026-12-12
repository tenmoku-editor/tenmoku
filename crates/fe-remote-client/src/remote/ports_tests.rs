//! `RemoteHost::listening_ports` over a session served in this process
//! (D § 8, "Detected"): what a program it started listens on, and the next
//! connection's set once the link is lost.

use super::super::{Conn, RemoteHost, served};
use crate::Connection;
use fe_host::{Pipe, ProcSpec, ProcStdio, ProcessHost as _};
use fe_remote_proto::testing::{self, accept_any};
use fe_remote_proto::{Config, Link, Mux, chan};
use std::io::{BufRead as _, BufReader};
use std::sync::mpsc;
use std::thread;

#[test]
fn a_programs_port_is_listed_and_a_new_session_lists_its_own() {
    let _watchdog = fe_remote_proto::testing::watchdog();
    let conn = Conn::new(served());
    let host = RemoteHost::new(conn.clone());
    let ports = host.listening_ports().unwrap();
    assert_eq!(
        ports.recv(),
        Some(Vec::new()),
        "assertion: nothing runs yet"
    );

    let listen = "use IO::Socket::IP; $| = 1; \
        my $s = IO::Socket::IP->new(Listen => 5, LocalHost => '127.0.0.1', LocalPort => 0) \
        or die; print $s->sockport, qq(\\n); sleep 1 while 1";
    let mut program = host
        .spawn(ProcSpec {
            program: "perl".into(),
            args: vec!["-e".into(), listen.into()],
            env: Vec::new(),
            cwd: "/".into(),
            stdio: ProcStdio {
                stdout: Pipe::Piped,
                ..ProcStdio::default()
            },
        })
        .unwrap();
    let mut said = String::new();
    BufReader::new(program.stdout.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let port: u16 = said.trim().parse().unwrap();
    while !ports.recv().unwrap().iter().any(|l| l.port == port) {}

    // A fresh session, with no programs: its set follows.
    conn.shutdown();
    conn.reconnected(served());
    assert_eq!(ports.recv(), Some(Vec::new()));
}

/// A connection whose server takes a ports watch and never answers it:
/// `asked` says the watch came, and `stopped` that the client let go of it.
fn withholding(asked: mpsc::Sender<()>, stopped: mpsc::Sender<()>) -> Connection {
    let (ours, theirs) = Link::pipe().unwrap();
    let config = Config {
        heartbeat: None,
        ..Config::default()
    };
    let server = config.clone();
    thread::spawn(move || {
        let (mux, _) = Mux::server(theirs, server, accept_any).unwrap();
        while let Some(incoming) = mux.accept() {
            if incoming.header.chan == chan::PORTS {
                asked.send(()).unwrap();
                if incoming.stream.stop_signal().wait() {
                    stopped.send(()).unwrap();
                }
                return;
            }
        }
    });
    let (mux, welcome) = Mux::client(ours, config, testing::location(), None).unwrap();
    Connection::over(mux, welcome)
}

#[test]
fn dropped_while_the_next_link_withholds_its_first_report_the_watch_is_cancelled() {
    let _watchdog = fe_remote_proto::testing::watchdog();
    let conn = Conn::new(served());
    let ports = RemoteHost::new(conn.clone()).listening_ports().unwrap();
    assert_eq!(ports.recv(), Some(Vec::new()));
    let (asked, watch_came) = mpsc::channel();
    let (stopped, let_go) = mpsc::channel();
    conn.shutdown();
    conn.reconnected(withholding(asked, stopped));
    watch_came.recv().unwrap();

    drop(ports);
    assert_eq!(let_go.recv(), Ok(()), "assertion: the watch is cancelled");
}
