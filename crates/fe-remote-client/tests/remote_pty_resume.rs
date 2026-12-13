//! A remote pty outlives its link (D § 7): the client's channel thread
//! keeps the terminal's socket, and on the session's next connection goes
//! on from where it had read, so the terminal gets every byte once and in
//! order, wherever the cut fell, and the shell gets what was typed
//! meanwhile. A tenmoku-server daemon in this process serves the links.
//! Waits have a deadline; none is a sleep.

#![cfg(unix)]

mod common;

use common::Host;
use fe_host::{LinkNotice, PtyControl, PtyEnds, PtyHost, PtySize, PtyStream};
use fe_remote_client::{Conn, Connection, RemoteHost};
use fe_remote_proto::testing::{Cut, Direction, Latency, cut, location};
use fe_remote_proto::{BUILD, Config as MuxConfig, Link, Mux, Resume};
use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::Duration;
use tempfile::TempDir;
use tenmoku_server::{Daemon, Paths};

/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

const SIZE: PtySize = PtySize {
    rows: 24,
    cols: 80,
    cell_width: 8,
    cell_height: 16,
};

/// A daemon in this process, and a project folder on it.
struct Server {
    daemon: Daemon,
    _host: Host,
    _dir: TempDir,
    cwd: PathBuf,
}

impl Server {
    fn new() -> Server {
        let host = Host::new();
        let runtime = host.dir.path();
        let paths = Paths::new(BUILD, Some(runtime), Some(runtime)).unwrap();
        let daemon = Daemon::claim(paths, tenmoku_server::Config::default())
            .unwrap()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cwd = std::fs::canonicalize(dir.path()).unwrap();
        Server {
            daemon,
            _host: host,
            _dir: dir,
            cwd,
        }
    }

    /// A connection that resumes `resume` over `link`'s ends, and the
    /// thread serving it.
    fn connect(
        &self,
        (ours, theirs): (Link, Link),
        resume: Option<Resume>,
    ) -> (Connection, JoinHandle<()>) {
        let daemon = self.daemon.clone();
        let served = thread::spawn(move || {
            // A cut link ends it, one way or another.
            let _ = daemon.serve(theirs);
        });
        let config = MuxConfig {
            heartbeat: None,
            ..MuxConfig::default()
        };
        let (mux, welcome) = Mux::client(ours, config, location(), resume).unwrap();
        (Connection::over(mux, welcome), served)
    }

    fn client(&self, link: (Link, Link)) -> (Client, JoinHandle<()>) {
        let (connection, served) = self.connect(link, None);
        let conn = Conn::new(connection);
        let remote = RemoteHost::new(conn.clone());
        (Client { conn, remote }, served)
    }

    /// Reconnects `client` once its server has seen the old link go,
    /// listing what its host says to.
    fn reconnect(&self, client: &Client, old: JoinHandle<()>) -> JoinHandle<()> {
        old.join().unwrap();
        let session = client.conn.current().unwrap().welcome().session;
        let resume = Resume {
            session,
            streams: client.remote.resume_streams(),
        };
        let (connection, served) = self.connect(Link::pipe().unwrap(), Some(resume));
        assert!(client.conn.reconnected(connection), "a fresh session");
        served
    }
}

#[derive(Clone)]
struct Client {
    conn: Conn,
    remote: RemoteHost,
}

/// A link that drops once `at` bytes have gone to the client.
fn cut_at(at: u64) -> (Link, Link) {
    let cut_at = Cut {
        direction: Direction::In,
        at,
    };
    cut(Latency::one_way(Duration::ZERO), cut_at).unwrap()
}

fn pipe() -> (Link, Link) {
    Link::pipe().unwrap()
}

/// A remote pty as the terminal holds it, its output, and its notices.
struct Pty {
    io: UnixStream,
    exited: UnixStream,
    control: Box<dyn PtyControl>,
    notices: mpsc::Receiver<LinkNotice>,
    output: Vec<u8>,
}

fn open(client: &Client, cwd: &Path, script: &str) -> Pty {
    let shell = ("/bin/sh".into(), vec!["-c".into(), script.into()]);
    let opened = client
        .remote
        .open(Some(shell), cwd, HashMap::new(), SIZE)
        .unwrap();
    let PtyEnds::Stream(PtyStream {
        io,
        exited,
        mut control,
    }) = opened.ends
    else {
        panic!("a remote pty that isn't a stream");
    };
    io.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    exited.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    let (told, notices) = mpsc::channel();
    control.watch_link(Box::new(move |notice| {
        let _ = told.send(notice);
    }));
    Pty {
        io,
        exited,
        control,
        notices,
        output: Vec::new(),
    }
}

impl Pty {
    fn type_in(&mut self, text: &str) {
        self.io.write_all(text.as_bytes()).unwrap();
    }

    fn read_more(&mut self) {
        let mut buf = [0; 4096];
        match self.io.read(&mut buf) {
            Ok(0) => panic!("the pty closed: {}", self.shown()),
            Ok(n) => self.output.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => panic!("{e}: {}", self.shown()),
        }
    }

    fn read_until(&mut self, text: &str) {
        let mut from = 0;
        while !self.output[from..]
            .windows(text.len())
            .any(|w| w == text.as_bytes())
        {
            from = self.output.len().saturating_sub(text.len());
            self.read_more();
        }
    }

    fn shown(&self) -> String {
        let tail = &self.output[self.output.len().saturating_sub(200)..];
        format!(
            "{} bytes, the last {:?}",
            self.output.len(),
            String::from_utf8_lossy(tail)
        )
    }

    fn notice(&self) -> LinkNotice {
        self.notices
            .recv_timeout(WAIT_LIMIT)
            .expect("a notice within the limit")
    }

    /// The exit's code, once the exit socket closes.
    fn exit(&mut self) -> Option<i32> {
        let mut byte = [0; 1];
        let n = self
            .exited
            .read(&mut byte)
            .expect("the exit within the limit");
        assert_eq!(n, 0, "the exit socket closes");
        self.control.exit_status().and_then(|s| s.code())
    }
}

/// A FIFO in `dir`.
fn fifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = Command::new("mkfifo").arg(&path).status().unwrap();
    assert!(made.success());
    path
}

/// What `seq 1 n` writes.
fn seq(n: u32) -> String {
    (1..=n).map(|i| format!("{i}\n")).collect()
}

#[test]
fn output_cut_inside_a_frame_reaches_the_terminal_once_and_in_order() {
    let server = Server::new();
    // Odd offsets well inside the output's frames.
    for at in [60_007, 150_011] {
        let (client, served) = server.client(cut_at(at));
        let script = "stty -onlcr -echo; echo start; seq 1 60000; echo done; read x; exit 7";
        let mut pty = open(&client, &server.cwd, script);
        while pty.output.len() < 20_000 {
            pty.read_more();
        }
        assert_eq!(pty.notice(), LinkNotice::Reconnecting);
        let _served = server.reconnect(&client, served);
        assert_eq!(pty.notice(), LinkNotice::Resumed);
        pty.read_until("done\n");
        let expected = format!("start\n{}done\n", seq(60000));
        assert!(
            pty.output == expected.as_bytes(),
            "cut at {at}: {} of {} bytes, differing from byte {}",
            pty.output.len(),
            expected.len(),
            (pty.output.iter().zip(expected.as_bytes()))
                .position(|(a, b)| a != b)
                .unwrap_or(pty.output.len().min(expected.len()))
        );
        pty.type_in("bye\n");
        assert_eq!(pty.exit(), Some(7));
        assert!(pty.notices.try_recv().is_err());
    }
}

#[test]
fn keystrokes_typed_while_the_link_is_down_reach_the_shell_once() {
    let server = Server::new();
    let (client, served) = server.client(pipe());
    let out = server.cwd.join("typed");
    // Far more than a window: what isn't held waits in the socket.
    const LINES: u32 = 40_000;
    let script = format!(
        "stty -echo -onlcr -icanon; echo ready; head -n {LINES} > {}; echo done",
        out.display()
    );
    let mut pty = open(&client, &server.cwd, &script);
    pty.read_until("ready\n");
    client.conn.current().unwrap().shutdown();
    assert_eq!(pty.notice(), LinkNotice::Reconnecting);

    let typed: String = (0..LINES).map(|i| format!("{i:0>63}\n")).collect();
    let mut writer = pty.io.try_clone().unwrap();
    let sent = typed.clone();
    let (wrote, written) = mpsc::channel();
    thread::spawn(move || {
        writer.write_all(sent.as_bytes()).unwrap();
        wrote.send(()).unwrap();
    });
    let _served = server.reconnect(&client, served);
    assert_eq!(pty.notice(), LinkNotice::Resumed);
    written.recv_timeout(WAIT_LIMIT).unwrap();
    pty.read_until("done\n");
    let got = std::fs::read_to_string(out).unwrap();
    assert!(got == typed, "{} of {} bytes", got.len(), typed.len());
}

#[test]
fn output_past_the_hosts_cap_is_told_as_a_gap_and_the_program_redraws() {
    let server = Server::new();
    let (client, served) = server.client(pipe());
    let go = fifo(&server.cwd, "go");
    let written = fifo(&server.cwd, "written");
    let script = format!(
        "trap 'echo winch' WINCH; stty -onlcr -echo; echo ready; read x < {}; \
         seq 1 400000; echo > {}; while :; do sleep 0.05; done",
        go.display(),
        written.display()
    );
    let mut pty = open(&client, &server.cwd, &script);
    pty.read_until("ready\n");
    client.conn.current().unwrap().shutdown();
    assert_eq!(pty.notice(), LinkNotice::Reconnecting);
    served.join().unwrap();
    // The program writes 2.6 MB with nobody there.
    std::fs::write(go, "go\n").unwrap();
    let (said, heard) = mpsc::channel();
    thread::spawn(move || said.send(std::fs::read(written).unwrap()));
    heard.recv_timeout(WAIT_LIMIT).unwrap();

    let _served = server.reconnect(&client, thread::spawn(|| {}));
    assert_eq!(pty.notice(), LinkNotice::Resumed);
    pty.read_until("winch\n");
    assert!(matches!(pty.notice(), LinkNotice::Gap { lost } if lost > 0));
    pty.control.kill();
}

#[test]
fn a_fresh_session_ends_the_pty_with_no_exit_status() {
    let server = Server::new();
    let (client, served) = server.client(pipe());
    let mut pty = open(&client, &server.cwd, "echo up; while :; do read x; done");
    pty.read_until("up");
    client.conn.current().unwrap().shutdown();
    assert_eq!(pty.notice(), LinkNotice::Reconnecting);
    served.join().unwrap();

    let (fresh, _served) = server.connect(pipe(), None);
    assert!(!client.conn.reconnected(fresh));
    assert_eq!(pty.notice(), LinkNotice::Ended);
    assert_eq!(pty.exit(), None);
}

#[test]
fn a_disconnect_ends_the_pty_with_no_exit_status() {
    let server = Server::new();
    let (client, _served) = server.client(pipe());
    let mut pty = open(&client, &server.cwd, "echo up; while :; do read x; done");
    pty.read_until("up");
    client.conn.current().unwrap().shutdown();
    client.conn.disconnected();
    // The channel's thread may see the disconnect before the lost link.
    let mut notice = pty.notice();
    if notice == LinkNotice::Reconnecting {
        notice = pty.notice();
    }
    assert_eq!(notice, LinkNotice::Ended);
    assert_eq!(pty.exit(), None);
}

#[test]
fn a_pty_let_go_while_the_link_is_down_is_hung_up_on_resume() {
    let server = Server::new();
    let (client, served) = server.client(pipe());
    let said = fifo(&server.cwd, "said");
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo up; while :; do read x; done",
        said.display()
    );
    let mut pty = open(&client, &server.cwd, &script);
    pty.read_until("up");
    client.conn.current().unwrap().shutdown();
    assert_eq!(pty.notice(), LinkNotice::Reconnecting);
    pty.control.kill();
    // The exit socket closing says the channel's thread has seen it.
    pty.exit();

    let (heard_tx, heard) = mpsc::channel();
    thread::spawn(move || heard_tx.send(std::fs::read_to_string(said).unwrap()));
    let _served = server.reconnect(&client, served);
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn a_link_lost_before_a_new_pty_is_listed_fails_its_open() {
    let server = Rc::new(Server::new());
    let (client, served) = server.client(pipe());
    let up = fifo(&server.cwd, "up");
    let said = fifo(&server.cwd, "said");
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo > {}; while :; do read x; done",
        said.display(),
        up.display()
    );
    // The shell has started: the link drops, and the window reconnects,
    // all before the pty is on the list a reconnect sends.
    RemoteHost::before_next_pty_is_listed({
        let (server, client) = (server.clone(), client.clone());
        move || {
            std::fs::read(up).unwrap();
            client.conn.current().unwrap().shutdown();
            assert!(client.remote.resume_streams().is_empty());
            let _served = server.reconnect(&client, served);
        }
    });
    let shell = ("/bin/sh".into(), vec!["-c".into(), script]);
    let error = client
        .remote
        .open(Some(shell), &server.cwd, HashMap::new(), SIZE)
        .expect_err("a pty the host was told nothing of");
    assert_eq!(error.kind(), io::ErrorKind::ConnectionAborted, "{error}");
    // The host hangs up what the resume didn't list.
    let (heard_tx, heard) = mpsc::channel();
    thread::spawn(move || heard_tx.send(std::fs::read_to_string(said).unwrap()));
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}
