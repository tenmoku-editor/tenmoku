//! `Open{Pty}` (D § 5, § 3): a session starts a shell on a pty of the
//! host's with alacritty_terminal's tty, on a dynamic channel of its own,
//! relays the shell's output, the client's input and resizes, and says how
//! the shell exited after its last output. The client going hangs the
//! shell up. Waits have a deadline; none is a sleep.

#![cfg(unix)]

mod common;

use common::{Host, client_config};
use fe_remote_proto::{
    ControlOp, Event, IoError, IoKind, Link, Mux, OpenTarget, Opened, PathBytes, PtyIn, PtyOpen,
    PtyOut, PtySize, Status, Stream, chan,
};
use std::ffi::CString;
use std::io::Read as _;
use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tenmoku_server::{Config, serve, socket_link};

/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

const SIZE: PtySize = PtySize {
    rows: 24,
    cols: 80,
    cell_width: 8,
    cell_height: 16,
};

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

/// A folder of the test's own, by its canonical path.
fn folder() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

fn sh(script: &str) -> Option<(String, Vec<String>)> {
    Some(("/bin/sh".into(), vec!["-c".into(), script.into()]))
}

fn pty_open(shell: Option<(String, Vec<String>)>, cwd: &Path) -> PtyOpen {
    PtyOpen {
        shell,
        cwd: PathBytes::from(cwd),
        env: Vec::new(),
        size: SIZE,
    }
}

/// A pty a test opened: its channel, its pid, and what it has written so
/// far.
struct Pty {
    stream: Stream,
    pid: u32,
    output: Vec<u8>,
}

/// `Open{Pty}`: the pty, or the host's error.
fn open(client: &Mux, open: PtyOpen) -> Result<Pty, IoError> {
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Pty(open)))
        .unwrap();
    let opened: Opened = match next(&mut reply) {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        Some(Event::End(Status::Error(e))) => return Err(e),
        other => panic!("the Open got {other:?}"),
    };
    assert_eq!(next(&mut reply), Some(Event::End(Status::Ok)));
    let mut stream = client.stream(opened.chan).unwrap();
    let pid = match next(&mut stream) {
        Some(Event::Data(body)) => match stream.decode(&body).unwrap() {
            PtyOut::Started { pid } => pid,
            other => panic!("the pty began with {other:?}"),
        },
        other => panic!("the pty began with {other:?}"),
    };
    Ok(Pty {
        stream,
        pid,
        output: Vec::new(),
    })
}

/// The stream's next event, failing the test past [`WAIT_LIMIT`].
fn next(stream: &mut Stream) -> Option<Event> {
    let deadline = Instant::now() + WAIT_LIMIT;
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(event) = stream.poll_recv(&mut cx) {
            return event;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "nothing came on channel {}", stream.chan());
        thread::park_timeout(left);
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

impl Pty {
    fn send(&self, body: PtyIn) {
        self.stream.send(&body).unwrap();
    }

    fn type_in(&self, text: &str) {
        self.send(PtyIn::Input(text.as_bytes().to_vec()));
    }

    /// The next body from the host; `None` at its direction's `End(Ok)`.
    fn body(&mut self) -> Option<PtyOut> {
        match next(&mut self.stream) {
            Some(Event::Data(body)) => Some(self.stream.decode(&body).unwrap()),
            Some(Event::End(Status::Ok)) => None,
            other => panic!("the pty got {other:?}"),
        }
    }

    /// Reads output until it holds `text`.
    fn read_until(&mut self, text: &str) {
        while !self.seen(text) {
            match self.body() {
                Some(PtyOut::Output(bytes)) => self.output.extend(bytes),
                other => panic!(
                    "{other:?} before {text:?}; the output was {:?}",
                    String::from_utf8_lossy(&self.output)
                ),
            }
        }
    }

    fn seen(&self, text: &str) -> bool {
        (self.output.windows(text.len())).any(|w| w == text.as_bytes())
    }

    /// Reads the rest of the output, then the exit, then the end of the
    /// host's direction: the exit's code.
    fn exit(&mut self) -> Option<i32> {
        loop {
            match self.body() {
                Some(PtyOut::Output(bytes)) => self.output.extend(bytes),
                Some(PtyOut::Exited(code)) => {
                    assert_eq!(self.body(), None, "the host's direction goes on");
                    return code;
                }
                other => panic!("{other:?} before the exit"),
            }
        }
    }
}

/// A FIFO in `dir`, and what a shell writes to it, as a receiver with a
/// deadline: the shell's trap says it got its SIGHUP through it.
fn fifo(dir: &Path) -> (PathBuf, mpsc::Receiver<String>) {
    let path = dir.join("said");
    let c = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c` is a valid C string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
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

/// A shell that says `hup` on `fifo` when it's hung up, and `ready` on
/// the pty once its trap is set.
fn hangs_up_to(fifo: &Path) -> Option<(String, Vec<String>)> {
    sh(&format!(
        "trap 'echo hup > {}; exit 0' HUP; echo ready; while :; do read line; done",
        fifo.display()
    ))
}

#[test]
fn a_shell_runs_on_a_channel_of_its_own_and_its_output_comes_before_its_exit() {
    let s = session();
    let (_dir, cwd) = folder();
    let mut pty = open(&s.client, pty_open(sh("echo hello from sh; exit 3"), &cwd)).unwrap();
    assert!(
        pty.stream.chan() >= chan::FIRST_DYNAMIC,
        "{}",
        pty.stream.chan()
    );
    assert!(pty.pid > 0);

    assert_eq!(pty.exit(), Some(3));
    assert!(
        pty.seen("hello from sh"),
        "{:?}",
        String::from_utf8_lossy(&pty.output)
    );
}

#[test]
fn each_pty_gets_a_channel_of_its_own() {
    let s = session();
    let (_dir, cwd) = folder();
    let mut first = open(&s.client, pty_open(sh("echo one"), &cwd)).unwrap();
    let mut second = open(&s.client, pty_open(sh("echo two"), &cwd)).unwrap();
    assert_ne!(first.stream.chan(), second.stream.chan());
    assert_ne!(first.pid, second.pid);

    assert_eq!(second.exit(), Some(0));
    assert_eq!(first.exit(), Some(0));
    assert!(first.seen("one") && !first.seen("two"));
    assert!(second.seen("two") && !second.seen("one"));
}

#[test]
fn typed_input_reaches_the_shell_and_the_pty_echoes_it() {
    let s = session();
    let (_dir, cwd) = folder();
    let mut pty = open(&s.client, pty_open(Some(("/bin/sh".into(), vec![])), &cwd)).unwrap();

    pty.type_in("echo $((6 * 7))\n");
    // The pty's echo of the line, then the shell's answer to it.
    pty.read_until("echo $((6 * 7))");
    pty.read_until("42");
    pty.type_in("exit 4\n");
    assert_eq!(pty.exit(), Some(4));
}

#[test]
fn a_resize_reaches_the_pty() {
    let s = session();
    let (_dir, cwd) = folder();
    let mut pty = open(
        &s.client,
        pty_open(sh("stty size; read line; stty size"), &cwd),
    )
    .unwrap();
    pty.read_until("24 80");

    pty.send(PtyIn::Resize(PtySize {
        rows: 30,
        cols: 100,
        cell_width: 8,
        cell_height: 16,
    }));
    pty.type_in("\n");
    assert_eq!(pty.exit(), Some(0));
    assert!(
        pty.seen("30 100"),
        "{:?}",
        String::from_utf8_lossy(&pty.output)
    );
}

#[test]
fn the_shell_starts_in_its_folder_with_its_environment() {
    let s = session();
    let (_dir, cwd) = folder();
    let open_it = PtyOpen {
        env: vec![("TENMOKU_TEST_VALUE".into(), "from the client".into())],
        ..pty_open(sh("pwd -P; echo \"$TENMOKU_TEST_VALUE\""), &cwd)
    };
    let mut pty = open(&s.client, open_it).unwrap();

    assert_eq!(pty.exit(), Some(0));
    let output = String::from_utf8_lossy(&pty.output);
    assert!(output.contains(&*cwd.to_string_lossy()), "{output:?}");
    assert!(output.contains("from the client"), "{output:?}");
}

#[test]
fn a_folder_that_isnt_one_starts_nothing() {
    let s = session();
    let (_dir, cwd) = folder();
    let file = cwd.join("file");
    std::fs::write(&file, "").unwrap();
    let missing = cwd.join("missing");

    let error = open(&s.client, pty_open(sh("echo ran"), &file))
        .err()
        .unwrap();
    assert_eq!(error.kind, IoKind::NotADirectory, "{error}");
    let error = open(&s.client, pty_open(sh("echo ran"), &missing))
        .err()
        .unwrap();
    assert_eq!(error.kind, IoKind::NotFound, "{error}");
}

#[test]
fn a_shell_that_wont_start_fails_the_open() {
    let s = session();
    let (_dir, cwd) = folder();
    let shell = Some((cwd.join("no-such-shell").display().to_string(), vec![]));

    let error = open(&s.client, pty_open(shell, &cwd)).err().unwrap();
    assert_eq!(error.kind, IoKind::NotFound, "{error}");
}

#[test]
fn dropping_the_channel_hangs_the_shell_up() {
    let s = session();
    let (_dir, cwd) = folder();
    let (said, heard) = fifo(&cwd);
    let mut pty = open(&s.client, pty_open(hangs_up_to(&said), &cwd)).unwrap();
    pty.read_until("ready");

    drop(pty);
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn a_lost_link_hangs_the_shell_up() {
    let s = session();
    let (_dir, cwd) = folder();
    let (said, heard) = fifo(&cwd);
    let mut pty = open(&s.client, pty_open(hangs_up_to(&said), &cwd)).unwrap();
    pty.read_until("ready");

    s.cut.shutdown(Shutdown::Both).unwrap();
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn output_past_the_channels_window_arrives_whole_and_in_order() {
    let s = session();
    let (_dir, cwd) = folder();
    // About twice the 1.25 MiB window, so it crosses only as the client
    // takes it and returns the credit. With no `\n` to `\r\n` mapping:
    // macOS's pty can repeat the `\r` of one when its queue fills.
    let flood = "stty -onlcr; i=0; while [ $i -lt 100000 ]; do echo \"line $i of the flood\"; i=$((i+1)); done";
    let mut pty = open(&s.client, pty_open(sh(&format!("{flood}; echo end")), &cwd)).unwrap();

    assert_eq!(pty.exit(), Some(0));
    let output = String::from_utf8_lossy(&pty.output);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), 100_001, "{} bytes", output.len());
    for (i, line) in lines[..100_000].iter().enumerate() {
        assert_eq!(*line, format!("line {i} of the flood"));
    }
    assert_eq!(lines[100_000], "end");
}

/// Kills the daemon a test's `--stdio` started, whatever the outcome.
struct KillDaemon(Option<u32>);

impl Drop for KillDaemon {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // SAFETY: kill has no memory preconditions.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
        }
    }
}

#[test]
fn without_a_shell_the_users_login_shell_starts_in_the_folder() {
    let host = Host::new();
    let (_dir, cwd) = folder();
    // The host user's shell, as the daemon's environment names it (sshd
    // sets SHELL): one that says who it is, where, and with what TERM_PROGRAM.
    let shell = host.home.join("my-login-shell");
    std::fs::write(
        &shell,
        "#!/bin/sh\nprintf 'my login shell in %s for %s\\n' \"$(pwd -P)\" \"$TERM_PROGRAM\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // Keeps macOS's `login` from printing the last login.
    std::fs::write(host.home.join(".hushlogin"), "").unwrap();
    let mut stdio = host.stdio();
    stdio.env("SHELL", &shell);
    let (client, _) =
        common::handshake(Link::spawn(&mut stdio).unwrap(), client_config(), None).unwrap();
    let _kill = KillDaemon(host.paths().daemon_pid());

    let open_it = PtyOpen {
        env: vec![("TERM_PROGRAM".into(), "tenmoku".into())],
        ..pty_open(None, &cwd)
    };
    let mut pty = open(&client, open_it).unwrap();
    assert_eq!(pty.exit(), Some(0));
    let said = format!("my login shell in {} for tenmoku", cwd.display());
    assert!(
        pty.seen(&said),
        "{:?}",
        String::from_utf8_lossy(&pty.output)
    );
}

/// Sends `len` bytes of input in bodies of at most `PTY_BYTES`.
fn type_bytes(pty: &Pty, len: usize) {
    let chunk = vec![b'x'; fe_remote_proto::PTY_BYTES];
    let mut left = len;
    while left > 0 {
        let n = left.min(chunk.len());
        pty.send(PtyIn::Input(chunk[..n].to_vec()));
        left -= n;
    }
}

/// A shell that reads none of its input, with the pty raw so the input
/// fills it (a canonical pty drops what overflows a line), and that says
/// `hup` on `fifo` when it's hung up.
fn deaf_to_input(fifo: &Path) -> Option<(String, Vec<String>)> {
    sh(&format!(
        "stty raw -echo; trap 'kill $!; echo hup > {}; exit 0' HUP; sleep 1000 & echo ready; wait",
        fifo.display()
    ))
}

/// Input past the pty's room and the host's hold, which the shell never
/// reads: the host stops taking it off the channel.
const SATURATING: usize = 1024 * 1024;

#[test]
fn dropping_the_channel_hangs_up_a_shell_whose_input_is_full() {
    let s = session();
    let (_dir, cwd) = folder();
    let (said, heard) = fifo(&cwd);
    let mut pty = open(&s.client, pty_open(deaf_to_input(&said), &cwd)).unwrap();
    pty.read_until("ready");
    type_bytes(&pty, SATURATING);

    drop(pty);
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn a_lost_link_hangs_up_a_shell_whose_input_is_full() {
    let s = session();
    let (_dir, cwd) = folder();
    let (said, heard) = fifo(&cwd);
    let mut pty = open(&s.client, pty_open(deaf_to_input(&said), &cwd)).unwrap();
    pty.read_until("ready");
    type_bytes(&pty, SATURATING);

    s.cut.shutdown(Shutdown::Both).unwrap();
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn input_past_the_hosts_hold_all_reaches_a_shell_that_echoes_nothing() {
    let s = session();
    let (_dir, cwd) = folder();
    // Several holds' worth, every byte of it read, none echoed: what the
    // host holds drains entirely while more waits on the channel.
    let len = 300_000;
    let script = format!("stty raw -echo; echo ready; head -c {len} | wc -c; echo done");
    let mut pty = open(&s.client, pty_open(sh(&script), &cwd)).unwrap();
    pty.read_until("ready");
    type_bytes(&pty, len);

    assert_eq!(pty.exit(), Some(0));
    assert!(
        pty.seen(&len.to_string()),
        "{:?}",
        String::from_utf8_lossy(&pty.output)
    );
    assert!(pty.seen("done"));
}
