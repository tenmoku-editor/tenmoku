//! `RemoteHost` as `ProcessHost` (D § 5, § 2.4): a tenmoku-server session
//! in this process runs the program, and its pipes, exit and signals work
//! as a local one's do; `which` and `login_path` answer from the host; and
//! a child flooding its stdout delays an echo on another child's channel
//! by at most the one chunk the host's writer is in the middle of, or the
//! small frames it holds, never both; and neither signals nor the release
//! wait for the host's answer. Every test runs under a watchdog; none sleeps.

#![cfg(unix)]

mod common;

use fe_host::{
    ErrPipe, LocalProcess, LoginShell, Pipe, ProcSpec, ProcStdio, ProcessHost, ProcessIo,
    ProcessKill,
};
use fe_remote_client::{Conn, Connection, LinkError, RemoteHost};
use fe_remote_proto::testing::watchdog;
use fe_remote_proto::{CHUNK, Config as MuxConfig, HEADER, Kind, Link, Location, Mux, PathBytes};
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead as _, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::Duration;
use tenmoku_server::Hosts;

/// SIGKILL's number, the same on every unix.
const SIGKILL: i32 = 9;

/// Each way: every call takes a round trip.
const ONE_WAY: Duration = Duration::from_millis(5);

/// What a resumable stream's `Data` body adds to its bytes: the offset and
/// the length, at most.
const CHUNK_FRAMING: usize = 16;

fn served(hosts: Hosts) -> (RemoteHost, UnixStream) {
    let served = common::Served::new(hosts, ONE_WAY);
    (RemoteHost::new(Conn::new(served.connection)), served.cut)
}

fn remote() -> RemoteHost {
    served(Hosts::local()).0
}

fn sh(script: &str, stdio: ProcStdio) -> ProcSpec {
    ProcSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        cwd: "/".into(),
        stdio,
    }
}

fn piped(stderr: ErrPipe) -> ProcStdio {
    ProcStdio {
        stdin: Pipe::Null,
        stdout: Pipe::Piped,
        stderr,
    }
}

/// The next line of a program's stdout.
fn line(stdout: &mut BufReader<Box<dyn Read + Send>>) -> String {
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    line.trim_end().to_owned()
}

/// Whether `pid` names a process here: the in-process server's programs
/// are this process's children.
fn alive(pid: u32) -> bool {
    Command::new("/bin/sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .unwrap()
        .success()
}

#[test]
fn output_has_both_streams_and_the_status() {
    let _hung = watchdog();
    let io = remote()
        .spawn(sh("echo out; echo err >&2; exit 3", piped(ErrPipe::Piped)))
        .unwrap();
    let output = io.output().unwrap();
    assert_eq!(output.stdout, b"out\n");
    assert_eq!(output.stderr, b"err\n");
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn stderr_to_stdout_reads_in_the_order_written() {
    let _hung = watchdog();
    let io = remote()
        .spawn(sh("echo 1; echo 2 >&2; echo 3", piped(ErrPipe::Stdout)))
        .unwrap();
    assert!(io.stderr.is_none());
    assert_eq!(io.output().unwrap().stdout, b"1\n2\n3\n");
}

#[test]
fn stdin_is_written_through_and_dropping_it_is_the_end() {
    let _hung = watchdog();
    let stdio = ProcStdio {
        stdin: Pipe::Piped,
        ..piped(ErrPipe::Null)
    };
    let mut io = remote().spawn(sh("cat", stdio)).unwrap();
    io.stdin.as_mut().unwrap().write_all(b"hello\n").unwrap();
    // `output` drops stdin first: `cat` reads its end.
    assert_eq!(io.output().unwrap().stdout, b"hello\n");
}

#[test]
fn env_and_cwd_are_the_programs() {
    let _hung = watchdog();
    let dir = tempfile::tempdir().unwrap();
    let cwd = std::fs::canonicalize(dir.path()).unwrap();
    let spec = ProcSpec {
        env: vec![("FE_REMOTE_TEST".into(), "set".into())],
        cwd: cwd.clone(),
        ..sh("echo $FE_REMOTE_TEST; pwd -P", piped(ErrPipe::Null))
    };
    let output = remote().spawn(spec).unwrap().output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text, format!("set\n{}\n", cwd.display()));
}

#[test]
fn a_program_that_cant_start_is_an_error() {
    let _hung = watchdog();
    let spec = ProcSpec {
        program: "/nonexistent/fe-remote-test".into(),
        ..sh("", ProcStdio::default())
    };
    let err = remote().spawn(spec).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[test]
fn try_wait_tells_the_exit_once_the_host_has() {
    let _hung = watchdog();
    let mut io = remote()
        .spawn(sh(
            "read line; exit 4",
            ProcStdio {
                stdin: Pipe::Piped,
                ..ProcStdio::default()
            },
        ))
        .unwrap();
    assert!(io.exited.try_wait().unwrap().is_none());
    io.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    // The host's answer comes on its own: nothing here asks again.
    let status = loop {
        if let Some(status) = io.exited.try_wait().unwrap() {
            break status;
        }
        thread::yield_now();
    };
    assert_eq!(status.code(), Some(4));
    assert_eq!(io.exited.wait().unwrap().code(), Some(4));
}

#[test]
fn kill_ends_the_tree_and_nothing_is_signalled_once_reaped() {
    let _hung = watchdog();
    let mut io = remote()
        .spawn(sh("sleep 30 & echo ready; wait", piped(ErrPipe::Null)))
        .unwrap();
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    assert!(io.kill.kill());
    assert_eq!(io.exited.kill().unwrap().signal(), Some(SIGKILL));
    // The background `sleep` held stdout: the whole group has gone.
    assert_eq!(stdout.read(&mut [0; 8]).unwrap(), 0);
    assert!(!io.kill.terminate());
    assert!(!io.kill.kill());
    assert!(!io.kill.interrupt());
}

#[test]
fn cancel_within_asks_first() {
    let _hung = watchdog();
    let script = "trap 'exit 5' TERM; echo ready; while :; do sleep 0.01; done";
    let mut io = remote().spawn(sh(script, piped(ErrPipe::Null))).unwrap();
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    let status = io.exited.cancel_within(Duration::from_secs(60)).unwrap();
    assert_eq!(status.code(), Some(5));
}

#[test]
fn interrupt_sends_sigint_to_the_tree() {
    let _hung = watchdog();
    let script = "trap 'echo interrupted; exit 7' INT; echo ready; while :; do sleep 0.01; done";
    let mut io = remote().spawn(sh(script, piped(ErrPipe::Null))).unwrap();
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    assert!(io.kill.interrupt());
    assert_eq!(line(&mut stdout), "interrupted");
    assert_eq!(io.exited.wait().unwrap().code(), Some(7));
}

#[test]
fn dropping_the_program_ends_and_reaps_it_on_the_host() {
    let _hung = watchdog();
    let io = remote()
        .spawn(sh("exec sleep 1000", ProcStdio::default()))
        .unwrap();
    let pid = io.pid;
    assert!(alive(pid));
    // The drop doesn't wait for the host: the release goes on its own.
    drop(io);
    while alive(pid) {
        thread::yield_now();
    }
}

#[test]
fn a_lost_link_fails_the_programs_calls_once_no_other_is_coming() {
    let _hung = watchdog();
    let served = common::Served::new(Hosts::local(), ONE_WAY);
    let conn = Conn::new(served.connection);
    let mut io = RemoteHost::new(conn.clone())
        .spawn(sh("echo ready; exec sleep 1000", piped(ErrPipe::Null)))
        .unwrap();
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    served.cut.shutdown(Shutdown::Both).unwrap();
    // Until this, a read and a wait would wait for the next connection
    // (remote_process_resume.rs).
    conn.disconnected();
    let lost = |e: &io::Error| matches!(LinkError::of(e), Some(LinkError::Lost(_)));
    let read = stdout.read(&mut [0; 8]).unwrap_err();
    assert!(lost(&read), "{read}");
    let wait = io.exited.wait().unwrap_err();
    assert!(wait.kind() == io::ErrorKind::NotConnected, "{wait}");
    assert!(!io.kill.kill());
}

/// A login shell whose `PATH` is `/login`, which finds every bare name in
/// `/login`.
struct Login;

impl LoginShell for Login {
    fn path(&self) -> Option<OsString> {
        Some("/login".into())
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        Some(Path::new("/login").join(program))
    }
}

#[test]
fn which_and_login_path_answer_from_the_host() {
    let _hung = watchdog();
    let (remote, _cut) = served(Hosts {
        process: Arc::new(LocalProcess::with_login_shell(Arc::new(Login))),
        ..Hosts::local()
    });
    assert_eq!(remote.login_path(), Some("/login".into()));
    assert_eq!(remote.which("cargo".as_ref()), Some("/login/cargo".into()));
    assert_eq!(remote.which("/x/cargo".as_ref()), Some("/x/cargo".into()));
    let spec = sh("", ProcStdio::default()).on_login_path(&remote);
    assert_eq!(spec.env, [("PATH".into(), "/login".into())]);
}

/// The host's writer to this side, a frame header at a time: each write
/// blocks until this side has read all of it, so nothing waits in an OS
/// buffer between the two, and a writer this side stops reading is stuck
/// inside the one write it made. It can be paused at a frame boundary.
#[derive(Clone, Default)]
struct Wire(Arc<(Mutex<WireState>, Condvar)>);

#[derive(Default)]
struct WireState {
    /// The write in progress, read up to `at`.
    buf: Vec<u8>,
    at: usize,
    writer_gone: bool,
    reader_gone: bool,
    /// Reading stops at the first frame boundary once this many frames
    /// have been read.
    pause_from: Option<usize>,
    /// How many frames had been read when a pause took hold.
    paused_at: Option<usize>,
    /// The current frame's header so far, and its bytes read.
    header: Vec<u8>,
    in_frame: usize,
    /// Every frame begun: its kind, its channel and its body's length.
    frames: Vec<(Kind, u16, usize)>,
}

impl Wire {
    fn lock(&self) -> MutexGuard<'_, WireState> {
        self.0.0.lock().unwrap()
    }

    fn wait<'a>(&self, st: MutexGuard<'a, WireState>) -> MutexGuard<'a, WireState> {
        self.0.1.wait(st).unwrap()
    }

    fn changed(&self) {
        self.0.1.notify_all();
    }

    /// Stops reading at the next frame boundary.
    fn pause(&self) {
        self.pause_from(0);
    }

    /// Stops reading at the first frame boundary once `n` frames have been
    /// read, and goes on until then.
    fn pause_from(&self, n: usize) {
        let mut st = self.lock();
        st.pause_from = Some(n);
        st.paused_at = None;
        drop(st);
        self.changed();
    }

    fn resume(&self) {
        let mut st = self.lock();
        st.pause_from = None;
        st.paused_at = None;
        drop(st);
        self.changed();
    }

    /// Waits until the pause has taken hold and the writer is stuck in a
    /// write: the frames read by then.
    fn stalled(&self) -> usize {
        let mut st = self.lock();
        loop {
            if let Some(at) = st.paused_at
                && st.at < st.buf.len()
            {
                return at;
            }
            st = self.wait(st);
        }
    }

    /// The kind and channel of the frame the writer is stuck in, once
    /// [`Wire::stalled`].
    fn stuck_in(&self) -> (Kind, u16) {
        let st = self.lock();
        let h = &st.buf[st.at..st.at + HEADER];
        (kind(h[4]), u16::from_le_bytes([h[6], h[7]]))
    }

    fn frames(&self) -> Vec<(Kind, u16, usize)> {
        self.lock().frames.clone()
    }

    /// Waits for a `Data` frame past the `from`th that `wanted` picks.
    fn frame_after(&self, from: usize, wanted: impl Fn(u16) -> bool) -> usize {
        let mut st = self.lock();
        loop {
            let found = (st.frames.iter().enumerate().skip(from))
                .find(|(_, (kind, chan, _))| *kind == Kind::Data && wanted(*chan));
            if let Some((i, _)) = found {
                return i;
            }
            st = self.wait(st);
        }
    }
}

struct WireWriter(Wire);

impl Write for WireWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let wire = &self.0;
        let mut st = wire.lock();
        while st.at < st.buf.len() && !st.reader_gone {
            st = wire.wait(st);
        }
        if st.reader_gone {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        st.buf = bytes.to_vec();
        st.at = 0;
        wire.changed();
        while st.at < st.buf.len() && !st.reader_gone {
            st = wire.wait(st);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for WireWriter {
    fn drop(&mut self) {
        self.0.lock().writer_gone = true;
        self.0.changed();
    }
}

struct WireReader(Wire);

impl Read for WireReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let wire = &self.0;
        let mut st = wire.lock();
        loop {
            let boundary = st.header.is_empty();
            let paused = st.pause_from.is_some_and(|n| st.frames.len() >= n);
            if paused && boundary {
                if st.paused_at.is_none() {
                    st.paused_at = Some(st.frames.len());
                    wire.changed();
                }
            } else if st.at < st.buf.len() {
                break;
            } else if st.writer_gone {
                return Ok(0);
            }
            st = wire.wait(st);
        }
        // The rest of the header, or the rest of the frame.
        let left = if st.header.len() < HEADER {
            HEADER - st.header.len()
        } else {
            frame_len(&st.header) - st.in_frame
        };
        let n = out.len().min(st.buf.len() - st.at).min(left);
        let at = st.at;
        out[..n].copy_from_slice(&st.buf[at..at + n]);
        st.at += n;
        st.in_frame += n;
        if st.header.len() < HEADER {
            let take = st.buf[at..at + n].to_vec();
            st.header.extend(take);
            if st.header.len() == HEADER {
                let h = &st.header;
                let kind = kind(h[4]);
                let chan = u16::from_le_bytes([h[6], h[7]]);
                let body = frame_len(h) - HEADER;
                st.frames.push((kind, chan, body));
            }
        }
        if st.header.len() == HEADER && st.in_frame == frame_len(&st.header) {
            st.header.clear();
            st.in_frame = 0;
        }
        wire.changed();
        Ok(n)
    }
}

impl Drop for WireReader {
    fn drop(&mut self) {
        self.0.lock().reader_gone = true;
        self.0.changed();
    }
}

/// A whole frame's length, from its header: the length field and what it
/// counts.
fn frame_len(header: &[u8]) -> usize {
    4 + u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize
}

fn kind(byte: u8) -> Kind {
    *Kind::ALL.iter().find(|kind| **kind as u8 == byte).unwrap()
}

/// A host whose programs are `LocalProcess`'s, telling a program's
/// `reads` each time the server reads the stdout of a program it runs as
/// that program: how much it had read before. It tells `signals`, if it has
/// one, each signal its programs' kill handles are sent.
struct Watched {
    local: LocalProcess,
    watched: Vec<(OsString, Mutex<mpsc::Sender<usize>>)>,
    signals: Option<mpsc::Sender<Signal>>,
}

/// Hosts whose server reads of `programs`' stdouts are told, in turn, on
/// the receivers. Those stdouts are read as they come, with no wait on
/// their pipes, which the writer's order these tests look at doesn't
/// depend on.
fn watching<const N: usize>(programs: [&str; N]) -> (Hosts, [mpsc::Receiver<usize>; N]) {
    let (watched, reads): (Vec<_>, Vec<_>) = (programs.iter())
        .map(|program| {
            let (send, reads) = mpsc::channel();
            ((OsString::from(program), Mutex::new(send)), reads)
        })
        .unzip();
    let hosts = Hosts {
        process: Arc::new(Watched {
            local: LocalProcess::default(),
            watched,
            signals: None,
        }),
        ..Hosts::local()
    };
    (hosts, reads.try_into().unwrap())
}

/// Hosts whose programs' signals are told, in turn, on the receiver.
fn recording_signals() -> (Hosts, mpsc::Receiver<Signal>) {
    let (send, signals) = mpsc::channel();
    let hosts = Hosts {
        process: Arc::new(Watched {
            local: LocalProcess::default(),
            watched: Vec::new(),
            signals: Some(send),
        }),
        ..Hosts::local()
    };
    (hosts, signals)
}

#[derive(Debug, PartialEq)]
enum Signal {
    Interrupt,
    Terminate,
    Kill,
}

/// A program's kill handle that says what it's sent, then sends it.
struct Recorded {
    inner: Arc<dyn ProcessKill>,
    signals: mpsc::Sender<Signal>,
}

impl ProcessKill for Recorded {
    fn terminate(&self) -> bool {
        let _ = self.signals.send(Signal::Terminate);
        self.inner.terminate()
    }

    fn kill(&self) -> bool {
        let _ = self.signals.send(Signal::Kill);
        self.inner.kill()
    }

    fn interrupt(&self) -> bool {
        let _ = self.signals.send(Signal::Interrupt);
        self.inner.interrupt()
    }
}

impl ProcessHost for Watched {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        let reads = (self.watched.iter())
            .find(|(program, _)| *program == spec.program)
            .map(|(_, reads)| reads.lock().unwrap().clone());
        let mut io = self.local.spawn(spec)?;
        if let Some(signals) = &self.signals {
            io.kill = Arc::new(Recorded {
                inner: io.kill,
                signals: signals.clone(),
            });
        }
        if let Some(reads) = reads {
            // With no pipe to wait on, the server reads as output comes, so
            // each read it begins is told here: the next once it has queued
            // what it read before.
            io.stdout_fd = None;
            io.stdout = (io.stdout.take()).map(|inner| {
                Box::new(Counted {
                    inner,
                    reads,
                    read: 0,
                }) as Box<dyn Read + Send>
            });
        }
        Ok(io)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        self.local.which(program)
    }

    fn login_path(&self) -> Option<OsString> {
        self.local.login_path()
    }
}

/// A reader that says each time it's read, and how much it had read
/// before. The server reads a program's stdout again only once it has
/// queued what it read before.
struct Counted {
    inner: Box<dyn Read + Send>,
    reads: mpsc::Sender<usize>,
    read: usize,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let _ = self.reads.send(self.read);
        let n = self.inner.read(buf)?;
        self.read += n;
        Ok(n)
    }
}

/// A session served in this process for `hosts`, its writer to this side
/// on `wire`.
fn served_on(wire: &Wire, hosts: Hosts) -> RemoteHost {
    let (up_reader, up_writer) = io::pipe().unwrap();
    let server_link = Link::new(up_reader, WireWriter(wire.clone()));
    let client_link = Link::new(WireReader(wire.clone()), up_writer);
    let config = tenmoku_server::Config {
        hosts: Arc::new(move || hosts.clone()),
        ..tenmoku_server::Config::default()
    };
    thread::spawn(move || tenmoku_server::serve(server_link, config));
    let quiet = MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "test".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let (mux, welcome) = Mux::client(client_link, quiet, location, None).unwrap();
    RemoteHost::new(Conn::new(Connection::over(mux, welcome)))
}

#[test]
fn a_flooding_child_delays_an_echo_on_another_channel_by_at_most_one_chunk() {
    let _hung = watchdog();
    let (hosts, [reads]) = watching(["/bin/cat"]);
    let wire = Wire::default();
    let remote = served_on(&wire, hosts);

    // The flood, read as fast as it comes.
    let mut flood = remote
        .spawn(sh("exec cat /dev/zero", piped(ErrPipe::Null)))
        .unwrap();
    let mut flooded = flood.stdout.take().unwrap();
    let (flowing_tx, flowing) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = vec![0; CHUNK];
        while flooded.read(&mut buf).is_ok_and(|n| n > 0) {
            let _ = flowing_tx.send(());
        }
    });
    flowing.recv().unwrap();
    let flood_chans: Vec<u16> = (wire.frames().iter())
        .filter(|(kind, chan, _)| *kind == Kind::Data && *chan >= 64)
        .map(|(_, chan, _)| *chan)
        .collect();
    let flood_chan = flood_chans[0];
    assert!(flood_chans.iter().all(|c| *c == flood_chan));

    let echo_spec = ProcSpec {
        program: "/bin/cat".into(),
        args: Vec::new(),
        stdio: ProcStdio {
            stdin: Pipe::Piped,
            ..piped(ErrPipe::Null)
        },
        ..sh("", ProcStdio::default())
    };
    let mut echo = remote.spawn(echo_spec).unwrap();
    // The server waits on `cat`'s stdout.
    reads.recv().unwrap();

    wire.pause();
    let paused_at = wire.stalled();
    echo.stdin.as_mut().unwrap().write_all(b"ping\n").unwrap();
    // The server read the echo and reads again: the echo is queued, behind
    // the write the host is stuck in.
    reads.recv().unwrap();
    wire.resume();

    let mut got = [0; 5];
    echo.stdout.as_mut().unwrap().read_exact(&mut got).unwrap();
    assert_eq!(&got, b"ping\n");
    let echoed = wire.frame_after(paused_at, |chan| chan >= 64 && chan != flood_chan);
    let frames = wire.frames();
    // The write the host was in: a chunk, or the small frames its writer
    // had coalesced.
    let ahead = flooded_ahead(&frames[paused_at..echoed], flood_chan);
    assert!(
        ahead <= CHUNK + CHUNK_FRAMING,
        "{ahead} bytes of the flood came ahead of the echo: {:?}",
        &frames[paused_at..=echoed]
    );
    drop(flood);
}

/// How much of the flood on `chan` `frames` carry, without their headers.
fn flooded_ahead(frames: &[(Kind, u16, usize)], chan: u16) -> usize {
    (frames.iter())
        .filter(|(kind, on, _)| *kind == Kind::Data && *on == chan)
        .map(|(_, _, body)| body)
        .sum()
}

#[test]
fn small_frames_the_writer_holds_put_no_chunk_ahead_of_an_echo() {
    let _hung = watchdog();
    let (hosts, [flood_reads, echo_reads]) = watching(["/bin/sh", "/bin/cat"]);
    let wire = Wire::default();
    let remote = served_on(&wire, hosts);
    let both = ProcStdio {
        stdin: Pipe::Piped,
        ..piped(ErrPipe::Null)
    };
    // A little output, then a chunk's worth in one write, each when told.
    let script = "read go; printf %0100d 0; read go; \
                  dd if=/dev/zero bs=65536 count=1 2>/dev/null; exec cat >/dev/null";
    let mut flood = remote.spawn(sh(script, both)).unwrap();
    let echo_spec = ProcSpec {
        program: "/bin/cat".into(),
        args: Vec::new(),
        ..sh("", both)
    };
    let mut echo = remote.spawn(echo_spec).unwrap();
    // The server waits on both stdouts.
    assert_eq!(flood_reads.recv().unwrap(), 0);
    assert_eq!(echo_reads.recv().unwrap(), 0);

    // The host's writer is stuck in an echo.
    wire.pause();
    let echo_in = echo.stdin.as_mut().unwrap();
    echo_in.write_all(b"x\n").unwrap();
    let held_at = wire.stalled();
    // The small output, then the chunk, are queued behind it.
    let flood_in = flood.stdin.as_mut().unwrap();
    flood_in.write_all(b"go\n").unwrap();
    assert_eq!(flood_reads.recv().unwrap(), 100);
    flood_in.write_all(b"go\n").unwrap();
    while flood_reads.recv().unwrap() < 100 + CHUNK {}

    // The writer takes the small output, holds it, and is stuck writing it
    // out; the echo is queued behind it. The acknowledgements of what was
    // typed, which go first, are read past.
    let data: Vec<u16> = (wire.frames().iter())
        .filter(|(kind, chan, _)| *kind == Kind::Data && *chan >= 64)
        .map(|(_, chan, _)| *chan)
        .collect();
    let [flood_chan, echo_chan] = data[..] else {
        panic!("each program's first body: {data:?}");
    };
    let mut small_at = held_at;
    while wire.stuck_in() != (Kind::Data, flood_chan) {
        wire.pause_from(small_at + 1);
        small_at = wire.stalled();
    }
    echo_in.write_all(b"ping\n").unwrap();
    assert_eq!(echo_reads.recv().unwrap(), 2);
    assert_eq!(echo_reads.recv().unwrap(), 2 + 5);
    wire.resume();

    let mut got = [0; 7];
    echo.stdout.as_mut().unwrap().read_exact(&mut got).unwrap();
    assert_eq!(&got, b"x\nping\n");
    let frames = wire.frames();
    let (_, _, small) = frames[small_at];
    assert!((100..=100 + CHUNK_FRAMING).contains(&small), "{small}");
    let echoed = wire.frame_after(small_at, |chan| chan == echo_chan);
    let ahead = flooded_ahead(&frames[small_at..echoed], flood_chan);
    assert!(
        ahead <= CHUNK + CHUNK_FRAMING,
        "{ahead} bytes of the flood came ahead of the echo: {:?}",
        &frames[small_at..=echoed]
    );
    drop(flood);
}

#[test]
fn signals_dont_wait_for_the_hosts_answer() {
    let _hung = watchdog();
    let (hosts, signals) = recording_signals();
    let wire = Wire::default();
    let remote = served_on(&wire, hosts);
    // The order the shell would run two traps in isn't the order the signals
    // came: bash defers INT's while it waits for a child, and runs TERM's at
    // once. So INT does nothing here, and the order is the host's to tell.
    let script = "trap : INT; trap 'exit 3' TERM; echo ready; while :; do sleep 0.01; done";
    let mut io = remote.spawn(sh(script, piped(ErrPipe::Null))).unwrap();
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    // Nothing the host sends reaches this side, its answers among it, until
    // the wire is resumed: a notebook's interrupt and the app's quit, on
    // the UI thread, don't wait for them.
    wire.pause();
    assert!(io.kill.interrupt());
    assert!(io.kill.terminate());
    wire.resume();
    // In the order sent.
    assert_eq!(signals.recv().unwrap(), Signal::Interrupt);
    assert_eq!(signals.recv().unwrap(), Signal::Terminate);
    assert_eq!(io.exited.wait().unwrap().code(), Some(3));
}

#[test]
fn dropping_the_exit_releases_the_program_without_the_hosts_answer() {
    let _hung = watchdog();
    let wire = Wire::default();
    let remote = served_on(&wire, Hosts::local());
    let io = remote
        .spawn(sh("exec sleep 1000", ProcStdio::default()))
        .unwrap();
    let pid = io.pid;
    // Nothing the host sends reaches this side, the release's answer among
    // it: the drop, on the UI thread say, doesn't wait for it.
    wire.pause();
    drop(io);
    while alive(pid) {
        thread::yield_now();
    }
    wire.resume();
}
