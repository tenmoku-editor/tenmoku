//! A remote program's stdio outlives its link (D § 3, § 7): the pipes go on,
//! on the session's next connection, from where they had been read, so every
//! byte arrives once and in order, wherever the cut fell; what was written
//! meanwhile reaches the program; output the host couldn't keep is told as a
//! gap; and the waits, kills and releases follow to the new connection. A
//! tenmoku-server daemon in this process serves the links. Every test runs
//! under a watchdog; none sleeps to pass.

#![cfg(unix)]

mod common;

use common::resume::{Client, Server, fifo, seq};
use fe_host::{
    ErrPipe, LinkNotice, Pipe, ProcSpec, ProcStdio, ProcessExit, ProcessHost, ProcessIo,
};
use fe_remote_client::{LinkError, RemoteHost};
use fe_remote_proto::Link;
use fe_remote_proto::testing::{Cut, Direction, Latency, cut, watchdog};
use std::io::{self, Read, Write as _};
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// `sh -c script` in the server's folder.
fn sh(server: &Server, script: &str, stdio: ProcStdio) -> ProcSpec {
    ProcSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        cwd: server.cwd.clone(),
        stdio,
    }
}

fn spawn(client: &Client, spec: ProcSpec) -> ProcessIo {
    client.remote.spawn(spec).unwrap()
}

const OUT: ProcStdio = ProcStdio {
    stdin: Pipe::Null,
    stdout: Pipe::Piped,
    stderr: ErrPipe::Null,
};

const BOTH_WAYS: ProcStdio = ProcStdio {
    stdin: Pipe::Piped,
    stdout: Pipe::Piped,
    stderr: ErrPipe::Piped,
};

/// What a pipe's reader thread has had: its bytes, and each notice with how
/// many bytes had come before it.
#[derive(Default)]
struct Got {
    bytes: Vec<u8>,
    notices: Vec<(LinkNotice, usize)>,
}

/// A thread reading a pipe to its end.
struct Reading {
    got: Arc<Mutex<Got>>,
    /// Said after each read, and at each notice.
    more: mpsc::Receiver<()>,
    done: JoinHandle<io::Result<()>>,
}

impl Reading {
    fn new(
        mut pipe: Box<dyn Read + Send>,
        link: Option<Box<dyn FnOnce(fe_host::LinkWatch) + Send>>,
    ) -> Reading {
        let got = Arc::new(Mutex::new(Got::default()));
        let (said, more) = mpsc::channel();
        if let Some(link) = link {
            let (got, said) = (got.clone(), said.clone());
            link(Box::new(move |notice| {
                let mut got = got.lock().unwrap();
                let at = got.bytes.len();
                got.notices.push((notice, at));
                let _ = said.send(());
            }));
        }
        let read = got.clone();
        let done = thread::spawn(move || {
            let mut buf = [0; 4096];
            loop {
                let n = pipe.read(&mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                read.lock().unwrap().bytes.extend_from_slice(&buf[..n]);
                let _ = said.send(());
            }
        });
        Reading { got, more, done }
    }

    fn until(&self, done: impl Fn(&Got) -> bool) {
        while !done(&self.got.lock().unwrap()) {
            if self.more.recv_timeout(WAIT_LIMIT).is_err() {
                let got = self.got.lock().unwrap();
                let tail = &got.bytes[got.bytes.len().saturating_sub(40)..];
                panic!(
                    "output within the limit: {} bytes, {:?}, the last {:?}",
                    got.bytes.len(),
                    got.notices,
                    String::from_utf8_lossy(tail)
                );
            }
        }
    }

    fn end(self) -> Got {
        self.done.join().unwrap().unwrap();
        std::mem::take(&mut self.got.lock().unwrap())
    }
}

fn told(got: &Got) -> Vec<LinkNotice> {
    got.notices.iter().map(|(notice, _)| *notice).collect()
}

fn alive(pid: u32) -> bool {
    Command::new("/bin/sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .unwrap()
        .success()
}

fn lost(error: &io::Error) -> bool {
    matches!(LinkError::of(error), Some(LinkError::Lost(_)))
}

#[test]
fn output_cut_inside_a_frame_arrives_once_and_in_order() {
    let _hung = watchdog();
    let server = Server::new();
    // Odd offsets well inside the output's frames.
    for at in [60_007, 150_011] {
        let cut_at = Cut {
            direction: Direction::In,
            at,
        };
        let link = cut(Latency::one_way(Duration::ZERO), cut_at).unwrap();
        let (client, served) = server.client(link);
        // The output waits for `start`, so the cut can't fall before the
        // spawn has returned and the pipes are watched.
        let script = "read x; seq 1 60000; seq 1 2000 >&2; read x; echo \"got $x\"; exit 7";
        let mut io = spawn(&client, sh(&server, script, BOTH_WAYS));
        let stdout = Reading::new(io.stdout.take().unwrap(), io.stdout_link.take());
        let stderr = Reading::new(io.stderr.take().unwrap(), io.stderr_link.take());
        io.stdin.as_mut().unwrap().write_all(b"start\n").unwrap();

        let _served = server.reconnect(&client, served);
        stdout.until(|got| got.bytes.ends_with(b"60000\n"));
        io.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
        let out = stdout.end();
        let expected = format!("{}got go\n", seq(60000));
        assert!(
            out.bytes == expected.as_bytes(),
            "cut at {at}: {} of {} bytes",
            out.bytes.len(),
            expected.len()
        );
        assert_eq!(told(&out), [LinkNotice::Reconnecting, LinkNotice::Resumed]);
        assert!(stderr.end().bytes == seq(2000).as_bytes(), "cut at {at}");
        // The exit is heard of on the new connection.
        let status = loop {
            if let Some(status) = io.exited.try_wait().unwrap() {
                break status;
            }
            thread::yield_now();
        };
        assert_eq!(status.code(), Some(7));
        assert_eq!(io.exited.wait().unwrap().code(), Some(7));
    }
}

#[test]
fn input_written_while_the_link_is_down_reaches_the_program_once() {
    let _hung = watchdog();
    let server = Server::new();
    let (client, served) = server.client(Link::pipe().unwrap());
    let mut io = spawn(&client, sh(&server, "echo ready; cat", BOTH_WAYS));
    let stdout = Reading::new(io.stdout.take().unwrap(), None);
    stdout.until(|got| got.bytes == b"ready\n");
    client.hang_up();

    // Far more than a window: the writer waits for the next link with the
    // rest, and its drop is the program's end of input.
    let typed: String = (0..40_000).map(|i| format!("{i:0>63}\n")).collect();
    let mut stdin = io.stdin.take().unwrap();
    let sent = typed.clone();
    let writer = thread::spawn(move || stdin.write_all(sent.as_bytes()));
    let _served = server.reconnect(&client, served);
    writer.join().unwrap().unwrap();
    let out = stdout.end();
    let expected = format!("ready\n{typed}");
    assert!(
        out.bytes == expected.as_bytes(),
        "{} of {} bytes",
        out.bytes.len(),
        expected.len()
    );
    assert_eq!(io.exited.wait().unwrap().code(), Some(0));
}

#[test]
fn input_left_by_a_program_dropped_while_down_still_arrives() {
    let _hung = watchdog();
    let server = Server::new();
    let (client, served) = server.client(Link::pipe().unwrap());
    let typed = server.cwd.join("typed");
    let done = fifo(&server.cwd, "done");
    let script = format!(
        "echo ready; cat > {}; echo ok > {}",
        typed.display(),
        done.display()
    );
    let stdio = ProcStdio {
        stdin: Pipe::Piped,
        stdout: Pipe::Null,
        stderr: ErrPipe::Null,
    };
    let mut io = spawn(&client, sh(&server, &script, stdio));
    client.hang_up();
    while client.conn.current().unwrap().mux().lost().is_none() {
        thread::yield_now();
    }
    let mut stdin = io.stdin.take().unwrap();
    stdin.write_all(b"held\n").unwrap();
    drop(stdin);
    let _served = server.reconnect(&client, served);
    assert_eq!(std::fs::read_to_string(done).unwrap(), "ok\n");
    assert_eq!(std::fs::read_to_string(typed).unwrap(), "held\n");
}

/// A program that writes more than the host keeps (10.9 MB past 8 MiB) once
/// told to, with nobody there, and then says so; and the reconnect.
fn overflow(server: &Server, watched: bool) -> (Client, ProcessIo, JoinHandle<()>) {
    let (client, served) = server.client(Link::pipe().unwrap());
    let go = fifo(&server.cwd, &format!("go-{watched}"));
    let written = fifo(&server.cwd, &format!("written-{watched}"));
    let script = format!(
        "echo ready; read x < {}; seq -f %.0f 1 1500000; echo > {}; read x",
        go.display(),
        written.display()
    );
    let stdio = ProcStdio {
        stdin: Pipe::Piped,
        ..OUT
    };
    let mut io = spawn(&client, sh(server, &script, stdio));
    let mut ready = [0; 6];
    io.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
    assert_eq!(&ready, b"ready\n");
    client.hang_up();
    served.join().unwrap();
    std::fs::write(go, "go\n").unwrap();
    std::fs::read(written).unwrap();
    let served = server.reconnect(&client, thread::spawn(|| {}));
    (client, io, served)
}

#[test]
fn output_past_the_hosts_cap_is_told_as_a_gap_and_the_program_runs_on() {
    let _hung = watchdog();
    let server = Server::new();
    let (_client, mut io, _served) = overflow(&server, true);
    let stdout = Reading::new(io.stdout.take().unwrap(), io.stdout_link.take());
    stdout.until(|got| got.bytes.ends_with(b"1500000\n"));
    assert!(io.exited.try_wait().unwrap().is_none(), "it runs on");
    io.stdin.as_mut().unwrap().write_all(b"bye\n").unwrap();
    let got = stdout.end();

    let expected = seq(1_500_000);
    let gaps: Vec<(u64, usize)> = (got.notices.iter())
        .filter_map(|(notice, at)| match notice {
            LinkNotice::Gap { lost } => Some((*lost, *at)),
            _ => None,
        })
        .collect();
    let [(lost, at)] = gaps[..] else {
        panic!("one gap: {gaps:?}");
    };
    let after = at + usize::try_from(lost).unwrap();
    assert!(lost > 0);
    assert_eq!(got.bytes.len() + (after - at), expected.len());
    assert!(got.bytes[..at] == expected.as_bytes()[..at]);
    assert!(got.bytes[at..] == expected.as_bytes()[after..]);
    assert_eq!(io.exited.wait().unwrap().code(), Some(0));
}

#[test]
fn a_gap_nobody_watches_for_fails_the_read() {
    let _hung = watchdog();
    let server = Server::new();
    let (_client, mut io, _served) = overflow(&server, false);
    let stdout = io.stdout.as_mut().unwrap();
    let mut rest = Vec::new();
    let error = stdout.read_to_end(&mut rest).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    // Nor is what follows the hole handed on.
    let again = stdout.read(&mut [0; 8]).unwrap_err();
    assert_eq!(again.kind(), io::ErrorKind::InvalidData, "{again}");
}

/// Wait for output so the server has finished opening the process channel
/// before the test cuts the link.
fn ready_process(client: &Client, server: &Server, script: &str) -> ProcessIo {
    let mut io = spawn(client, sh(server, &format!("echo ready; {script}"), OUT));
    let mut ready = [0; 6];
    io.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
    assert_eq!(&ready, b"ready\n");
    io
}

#[test]
fn a_wait_and_a_kill_started_while_down_are_done_on_the_next_connection() {
    let _hung = watchdog();
    let server = Server::new();
    let (client, served) = server.client(Link::pipe().unwrap());
    let go = fifo(&server.cwd, "go");
    let mut exits = ready_process(
        &client,
        &server,
        &format!("read x < {}; exit 4", go.display()),
    );
    let mut runs = ready_process(&client, &server, "exec sleep 1000");
    client.hang_up();
    while client.conn.current().unwrap().mux().lost().is_none() {
        thread::yield_now();
    }
    // A signal isn't held for the next link.
    assert!(!runs.kill.kill());
    // Not exited, as often as it's asked while the link is down.
    for _ in 0..3 {
        assert!(runs.exited.try_wait().unwrap().is_none());
    }
    let waited = thread::spawn(move || exits.exited.wait());
    let killed = thread::spawn(move || runs.exited.kill());
    let _served = server.reconnect(&client, served);
    std::fs::write(go, "go\n").unwrap();
    assert_eq!(waited.join().unwrap().unwrap().code(), Some(4));
    assert!(
        killed.join().unwrap().unwrap().code().is_none(),
        "signalled"
    );
}

/// A pipe's end that, once `muted`, reads on and drops what comes: what the
/// host sends is lost on the way.
struct Muted {
    from: Box<dyn Read + Send>,
    muted: Arc<AtomicBool>,
}

impl Read for Muted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.from.read(buf)?;
            if n == 0 || !self.muted.load(Ordering::SeqCst) {
                return Ok(n);
            }
        }
    }
}

#[test]
fn a_reaping_whose_answer_is_lost_still_says_how_the_program_ended() {
    let _hung = watchdog();
    let server = Server::new();
    type Reap = fn(&mut dyn ProcessExit) -> io::Result<ExitStatus>;
    let cases: [(&str, &str, Reap); 3] = [
        ("wait", "exit 4", |exit| exit.wait()),
        ("kill", "exec sleep 1000", |exit| exit.kill()),
        ("cancel", "exec sleep 1000", |exit| {
            exit.cancel_within(Duration::from_secs(20))
        }),
    ];
    for (what, script, reap) in cases {
        let muted = Arc::new(AtomicBool::new(false));
        let (mut ours, theirs) = Link::pipe().unwrap();
        ours.reader = Box::new(Muted {
            from: ours.reader,
            muted: muted.clone(),
        });
        let (client, served) = server.client((ours, theirs));
        let mut io = spawn(&client, sh(&server, script, ProcStdio::default()));
        let pid = io.pid;
        let reaped = thread::spawn(move || {
            RemoteHost::before_next_reap(move || muted.store(true, Ordering::SeqCst));
            reap(&mut *io.exited)
        });
        // Reaped on the host, which has sent its answer into the void.
        while alive(pid) {
            thread::yield_now();
        }
        client.hang_up();
        client.until_lost();
        let _served = server.reconnect(&client, served);
        let status = reaped
            .join()
            .unwrap()
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        match what {
            "wait" => assert_eq!(status.code(), Some(4)),
            _ => assert!(status.signal().is_some(), "{what}: {status}"),
        }
    }
}

#[test]
fn input_written_once_no_connection_will_take_it_fails() {
    let _hung = watchdog();
    let server = Server::new();
    // No connection is coming, or one of a fresh session is put in.
    for fresh in [false, true] {
        let (client, served) = server.client(Link::pipe().unwrap());
        let mut io = spawn(&client, sh(&server, "exec sleep 1000", BOTH_WAYS));
        client.hang_up();
        served.join().unwrap();
        client.until_lost();
        let _served = if fresh {
            let (connection, served) = server.connect(Link::pipe().unwrap(), None);
            assert!(!client.conn.reconnected(connection));
            Some(served)
        } else {
            client.conn.disconnected();
            None
        };
        let error = io.stdin.as_mut().unwrap().write_all(b"late\n").unwrap_err();
        assert!(lost(&error), "fresh {fresh}: {error}");
    }
}

#[test]
fn a_program_whose_stdout_is_dropped_with_stdin_held_loses_the_pipe() {
    let _hung = watchdog();
    let server = Server::new();
    // With the link up, and with it down until after the drop.
    for down in [false, true] {
        let (client, served) = server.client(Link::pipe().unwrap());
        let gone = fifo(&server.cwd, &format!("gone-{down}"));
        // `yes` ends only once its writes fail.
        let script = format!("yes 2>/dev/null; echo gone > {}", gone.display());
        let mut io = spawn(&client, sh(&server, &script, BOTH_WAYS));
        let mut first = [0; 2];
        let mut stdout = io.stdout.take().unwrap();
        stdout.read_exact(&mut first).unwrap();
        let _served = if down {
            client.hang_up();
            client.until_lost();
            drop(stdout);
            server.reconnect(&client, served)
        } else {
            drop(stdout);
            served
        };
        assert_eq!(std::fs::read_to_string(gone).unwrap(), "gone\n");
        // Stdin is held still, and the program is its owner's to reap.
        assert_eq!(io.exited.wait().unwrap().code(), Some(0));
        drop(io.stdin);
    }
}

#[test]
fn a_program_let_go_while_the_link_is_down_is_released_on_resume() {
    let _hung = watchdog();
    let server = Server::new();
    let (client, served) = server.client(Link::pipe().unwrap());
    let io = ready_process(&client, &server, "exec sleep 1000");
    let pid = io.pid;
    client.hang_up();
    while client.conn.current().unwrap().mux().lost().is_none() {
        thread::yield_now();
    }
    drop(io);
    assert!(alive(pid), "nothing has told the host");
    let _served = server.reconnect(&client, served);
    while alive(pid) {
        thread::yield_now();
    }
}

#[test]
fn a_fresh_session_loses_the_program() {
    let _hung = watchdog();
    let server = Server::new();
    let (client, served) = server.client(Link::pipe().unwrap());
    let mut io = spawn(&client, sh(&server, "echo up; exec sleep 1000", BOTH_WAYS));
    let stdout = Reading::new(io.stdout.take().unwrap(), io.stdout_link.take());
    stdout.until(|got| got.bytes == b"up\n");
    client.hang_up();
    served.join().unwrap();

    let (fresh, _served) = server.connect(Link::pipe().unwrap(), None);
    assert!(!client.conn.reconnected(fresh));
    let error = stdout.done.join().unwrap().unwrap_err();
    assert!(lost(&error), "{error}");
    let got = stdout.got.lock().unwrap();
    assert_eq!(told(&got).last(), Some(&LinkNotice::Ended));
    let wait = io.exited.wait().unwrap_err();
    assert!(lost(&wait), "{wait}");
    assert!(!io.kill.kill());
}
