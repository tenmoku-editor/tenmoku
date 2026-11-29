//! `RemoteHost` as `PtyHost` (D § 5, § 11, § 12): a tenmoku-server session
//! in this process, over the injected-latency `Delayed` link, runs the
//! shell, and the terminal gets a `PtyStream` (fe-terminal's loop drives
//! it as it drives a local pty): its socket carries the output and the
//! input, its exit socket closes after the last output, and its control
//! resizes, reads the exit's status and hangs up. Waits have a deadline;
//! none is a sleep.

#![cfg(unix)]

use fe_host::{PtyControl, PtyEnds, PtyHost, PtySize, PtyStream};
use fe_remote_client::{Conn, Connection, RemoteHost};
use fe_remote_proto::testing::{Latency, delayed};
use fe_remote_proto::window::INITIAL_WINDOW;
use fe_remote_proto::{Config as MuxConfig, Location, Mux, PathBytes};
use fe_terminal::{GridSize, Terminal, TerminalEvent, TerminalOptions};
use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;
use tenmoku_server::Config;

/// Each way: a keystroke's echo takes a round trip.
const ONE_WAY: Duration = Duration::from_millis(10);
/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

const SIZE: PtySize = PtySize {
    rows: 24,
    cols: 80,
    cell_width: 8,
    cell_height: 16,
};

/// A host over a session served in this process, its link delayed, and
/// the end of the link to cut.
struct Served {
    remote: RemoteHost,
    cut: UnixStream,
}

fn served() -> Served {
    let (client, server) = UnixStream::pair().unwrap();
    let server = tenmoku_server::socket_link(server).unwrap();
    thread::spawn(move || tenmoku_server::serve(server, Config::default()));
    let cut = client.try_clone().unwrap();
    let link = delayed(
        tenmoku_server::socket_link(client).unwrap(),
        Latency::one_way(ONE_WAY),
    );
    let config = MuxConfig {
        heartbeat: None,
        window: INITIAL_WINDOW,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "test".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let (mux, welcome) = Mux::client(link, config, location, None).unwrap();
    let remote = RemoteHost::new(Conn::new(Connection::over(mux, welcome)));
    Served { remote, cut }
}

/// A project folder, by its canonical path.
fn project() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn sh(script: &str) -> Option<(String, Vec<String>)> {
    Some(("/bin/sh".into(), vec!["-c".into(), script.into()]))
}

/// A remote pty as the terminal holds it, and its output so far.
struct Pty {
    pid: u32,
    io: UnixStream,
    exited: UnixStream,
    control: Box<dyn PtyControl>,
    output: Vec<u8>,
}

fn open(
    remote: &RemoteHost,
    shell: Option<(String, Vec<String>)>,
    cwd: &Path,
    env: HashMap<String, String>,
) -> io::Result<Pty> {
    let opened = remote.open(shell, cwd, env, SIZE)?;
    let PtyEnds::Stream(PtyStream {
        io,
        exited,
        control,
    }) = opened.ends
    else {
        panic!("a remote pty that isn't a stream");
    };
    io.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    exited.set_read_timeout(Some(WAIT_LIMIT)).unwrap();
    Ok(Pty {
        pid: opened.pid,
        io,
        exited,
        control,
        output: Vec::new(),
    })
}

impl Pty {
    fn type_in(&mut self, text: &str) {
        self.io.write_all(text.as_bytes()).unwrap();
    }

    /// Reads output until it holds `text`.
    fn read_until(&mut self, text: &str) {
        let mut buf = [0; 4096];
        while !self.seen(text.as_bytes()) {
            match self.io.read(&mut buf) {
                Ok(0) => panic!("the pty closed before {text:?}: {}", self.shown()),
                Ok(n) => self.output.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => panic!("{e} before {text:?}: {}", self.shown()),
            }
        }
    }

    fn seen(&self, bytes: &[u8]) -> bool {
        self.output.windows(bytes.len()).any(|w| w == bytes)
    }

    fn shown(&self) -> String {
        format!("{:?}", String::from_utf8_lossy(&self.output))
    }

    /// Waits for the exit socket to close, then takes what output is in
    /// the socket already, without waiting: the host's side writes all
    /// of it before it says the shell exited.
    fn exit(&mut self) -> Option<std::process::ExitStatus> {
        let mut byte = [0; 1];
        let n = self
            .exited
            .read(&mut byte)
            .expect("the exit within the limit");
        assert_eq!(n, 0, "the exit socket closes");
        self.io.set_nonblocking(true).unwrap();
        let mut buf = [0; 4096];
        loop {
            match self.io.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => self.output.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        self.control.exit_status()
    }
}

/// A FIFO in `dir` (made by `mkfifo`), and what a shell writes to it, as
/// a receiver with a deadline: a shell's trap says it got its SIGHUP.
fn fifo(dir: &Path) -> (PathBuf, mpsc::Receiver<String>) {
    let path = dir.join("said");
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let (said, heard) = mpsc::channel();
    let reading = path.clone();
    thread::spawn(move || {
        // Opening blocks until the shell opens it to write.
        let mut text = String::new();
        std::fs::File::open(reading)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let _ = said.send(text);
    });
    (path, heard)
}

#[test]
fn typed_input_echoes_after_a_round_trip_over_the_delayed_link() {
    let s = served();
    let (_dir, cwd) = project();
    let mut pty = open(
        &s.remote,
        Some(("/bin/sh".into(), vec![])),
        &cwd,
        HashMap::new(),
    )
    .unwrap();
    assert!(pty.pid > 0);

    pty.type_in("echo $((6 * 7))\n");
    // The host's pty echoes the line, then the shell answers it.
    pty.read_until("echo $((6 * 7))");
    pty.read_until("42");
    pty.type_in("exit 4\n");
    assert_eq!(pty.exit().and_then(|s| s.code()), Some(4));
}

#[test]
fn the_exit_comes_after_the_shells_last_output() {
    let s = served();
    let (_dir, cwd) = project();
    let mut pty = open(
        &s.remote,
        sh("echo the last words; exit 5"),
        &cwd,
        HashMap::new(),
    )
    .unwrap();

    let status = pty.exit();
    assert!(pty.seen(b"the last words"), "{}", pty.shown());
    assert_eq!(status.and_then(|s| s.code()), Some(5));
}

#[test]
fn a_resize_reaches_the_remote_pty() {
    let s = served();
    let (_dir, cwd) = project();
    let mut pty = open(
        &s.remote,
        sh("stty size; read line; stty size"),
        &cwd,
        HashMap::new(),
    )
    .unwrap();
    pty.read_until("24 80");

    pty.control.resize(PtySize {
        rows: 30,
        cols: 100,
        cell_width: 8,
        cell_height: 16,
    });
    pty.type_in("\n");
    pty.read_until("30 100");
}

#[test]
fn a_task_runs_in_the_project_folder_with_the_terminals_environment_and_marks() {
    let s = served();
    let (_dir, cwd) = project();
    // What a terminal session adds for Tenmoku's shell integration
    // (docs/terminal-shell-integration.md), and an OSC 133 mark as a
    // shell's snippet prints it: both cross untouched.
    let env = HashMap::from([
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("TERM_PROGRAM".to_owned(), "tenmoku".to_owned()),
    ]);
    let script = "pwd -P; printf '\\033]133;A\\007'; echo \"$TERM_PROGRAM $TERM\"; exit 2";
    let mut pty = open(&s.remote, sh(script), &cwd, env).unwrap();

    let status = pty.exit();
    assert!(
        pty.seen(cwd.to_string_lossy().as_bytes()),
        "{}",
        pty.shown()
    );
    assert!(pty.seen(b"\x1b]133;A\x07"), "{}", pty.shown());
    assert!(pty.seen(b"tenmoku xterm-256color"), "{}", pty.shown());
    assert_eq!(status.and_then(|s| s.code()), Some(2));
}

#[test]
fn a_folder_the_host_hasnt_fails_the_open() {
    let s = served();
    let (_dir, cwd) = project();
    let missing = cwd.join("missing");

    let error = open(&s.remote, sh("echo ran"), &missing, HashMap::new())
        .err()
        .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
}

#[test]
fn the_terminal_dropping_the_pty_hangs_the_remote_shell_up() {
    let s = served();
    let (_dir, cwd) = project();
    let (said, heard) = fifo(&cwd);
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo ready; while :; do read line; done",
        said.display()
    );
    let mut pty = open(&s.remote, sh(&script), &cwd, HashMap::new()).unwrap();
    pty.read_until("ready");

    // As fe-terminal's `StreamPty` does when it's dropped.
    pty.control.kill();
    drop(pty);
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn a_lost_link_ends_the_pty_with_no_exit_status() {
    let s = served();
    let (_dir, cwd) = project();
    let mut pty = open(
        &s.remote,
        sh("echo up; while :; do read line; done"),
        &cwd,
        HashMap::new(),
    )
    .unwrap();
    pty.read_until("up");

    s.cut.shutdown(Shutdown::Both).unwrap();
    assert_eq!(pty.exit(), None);
}

/// A terminal session on `remote`'s pty, as a remote window's terminal
/// view starts one, and its events, forwarded to wait on with a deadline.
fn session(
    remote: &RemoteHost,
    shell: Option<(String, Vec<String>)>,
    cwd: &Path,
) -> (Terminal, mpsc::Receiver<TerminalEvent>) {
    let options = TerminalOptions {
        shell,
        ..TerminalOptions::new(cwd)
    };
    let size = GridSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let (terminal, events) = Terminal::spawn_on(remote, options, size, None).unwrap();
    let (send, forwarded) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(event) = events.recv_blocking() {
            if send.send(event).is_err() {
                break;
            }
        }
    });
    (terminal, forwarded)
}

/// Waits for `done` to hold of the terminal, checking after each event.
fn until(
    terminal: &Terminal,
    events: &mpsc::Receiver<TerminalEvent>,
    what: &str,
    done: impl Fn(&Terminal) -> bool,
) {
    while !done(terminal) {
        let event = events.recv_timeout(WAIT_LIMIT);
        assert!(event.is_ok(), "no {what}: {:?}", terminal.snapshot().text());
    }
}

#[test]
fn a_terminal_session_runs_on_the_remote_pty_through_its_own_loop() {
    let s = served();
    let (_dir, cwd) = project();
    let (terminal, events) = session(&s.remote, Some(("/bin/sh".into(), vec![])), &cwd);

    terminal.input(&b"echo $((6 * 7))\n"[..]);
    until(&terminal, &events, "answer", |t| {
        t.snapshot().text().contains("\n42")
    });
    terminal.input(&b"exit 3\n"[..]);
    loop {
        match events.recv_timeout(WAIT_LIMIT).expect("the exit") {
            TerminalEvent::Exited(code) => return assert_eq!(code, Some(3)),
            _ => continue,
        }
    }
}

#[test]
fn the_remote_shells_integration_reaches_the_terminal() {
    let s = served();
    let (_dir, cwd) = project();
    // As a shell's snippet reports its folder (OSC 7) and marks a prompt
    // (OSC 133), with the host's name in the URL.
    let script = "printf '\\033]7;file://neon/srv/app\\007\\033]133;A\\007$ '; read line";
    let (terminal, events) = session(&s.remote, sh(script), &cwd);

    until(&terminal, &events, "OSC 7 cwd and a prompt mark", |t| {
        t.cwd().as_deref() == Some(Path::new("/srv/app")) && !t.command_blocks().is_empty()
    });
}
