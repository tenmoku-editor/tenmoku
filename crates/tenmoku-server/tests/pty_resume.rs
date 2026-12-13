//! A session keeps its resumable ptys through the grace (D § 3, § 7): a
//! pty whose link drops keeps running, its output collecting for the
//! client, and the session's next link resumes the channel from the
//! client's `recv_next`, so the bytes the client gets are the bytes the
//! program wrote, wherever the cut fell. Past the 1 MiB cap the resume
//! answers with a `Gap`, and the client's resize to the size the pty has
//! makes the program redraw. A grace that ends tears the shell down with
//! the session (TERM, KILL `TERM_WAIT` later). Waits have a deadline;
//! none is a sleep.
//!
//! The programs run with `stty -onlcr -echo`, so what they write is what
//! arrives, byte for byte.

#![cfg(unix)]

mod common;

use common::{Host, claim_daemon, client_config, run_daemon, serve_client, wait_within};
use fe_remote_proto::testing::{self, Cut, Direction, Latency};
use fe_remote_proto::{
    ControlOp, Event, Mux, OpenTarget, Opened, PathBytes, PtyIn, PtyOpen, PtyOut, PtySize,
    ResumableStream, Resume, SessionToken, Status, StreamEvent, StreamResume, chan,
};
use std::ffi::CString;
use std::io::Read as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use tenmoku_server::{Config, Daemon, TERM_WAIT};

/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// What the client keeps of its own input while the link is down.
const CLIENT_CAP: usize = 64 * 1024;

const SIZE: PtySize = PtySize {
    rows: 24,
    cols: 80,
    cell_width: 8,
    cell_height: 16,
};

/// A folder of the test's own, by its canonical path.
fn folder() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    (dir, path)
}

/// `Open{Pty}` of a resumable pty running `script` in `sh`.
fn resumable(script: &str, cwd: &Path) -> PtyOpen {
    PtyOpen {
        shell: Some(("/bin/sh".into(), vec!["-c".into(), script.into()])),
        cwd: PathBytes(cwd.as_os_str().as_bytes().to_vec()),
        env: Vec::new(),
        size: SIZE,
        resumable: true,
    }
}

/// A resumable pty's client end, and what has come on it.
struct Pty {
    stream: ResumableStream,
    pid: u32,
    output: Vec<u8>,
    /// The `Gap`s it got, in bytes lost.
    gaps: Vec<u64>,
}

/// Opens `open` on `client`, and takes its channel up as resumable.
fn open(client: &Mux, open: PtyOpen) -> Pty {
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Pty(open)))
        .unwrap();
    let opened: Opened = match reply.recv() {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        other => panic!("the Open got {other:?}"),
    };
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    let stream = client.resumable(opened.chan, CLIENT_CAP).unwrap();
    let mut pty = Pty {
        stream,
        pid: 0,
        output: Vec::new(),
        gaps: Vec::new(),
    };
    pty.pid = match pty.body() {
        Some(PtyOut::Started { pid }) => pid,
        other => panic!("the pty began with {other:?}"),
    };
    pty
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

impl Pty {
    fn chan(&self) -> u16 {
        self.stream.chan()
    }

    /// The stream's next event, failing the test past [`WAIT_LIMIT`].
    fn next(&mut self) -> Option<StreamEvent> {
        let deadline = Instant::now() + WAIT_LIMIT;
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut cx = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(event) = self.stream.poll_recv(&mut cx) {
                return event;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "nothing came on channel {} after {} bytes, the last {:?}",
                self.chan(),
                self.output.len(),
                String::from_utf8_lossy(&self.output[self.output.len().saturating_sub(200)..])
            );
            thread::park_timeout(left);
        }
    }

    /// The next body from the host, noting gaps on the way; `None` at its
    /// direction's `End(Ok)`.
    fn body(&mut self) -> Option<PtyOut> {
        loop {
            match self.next() {
                Some(StreamEvent::Data(body)) => return Some(self.stream.decode(&body).unwrap()),
                Some(StreamEvent::Gap(lost)) => self.gaps.push(lost),
                Some(StreamEvent::End(Status::Ok)) => return None,
                other => panic!("the pty got {other:?}"),
            }
        }
    }

    fn send(&self, body: PtyIn) {
        self.stream.send(&body).unwrap();
    }

    fn type_in(&self, text: &str) {
        self.send(PtyIn::Input(text.as_bytes().to_vec()));
    }

    /// Reads output until it holds `text`.
    fn read_until(&mut self, text: &str) {
        while !self.seen(text) {
            match self.body() {
                Some(PtyOut::Output(bytes)) => self.output.extend(bytes),
                other => panic!(
                    "{other:?} before {text:?}; the output ended {:?}",
                    String::from_utf8_lossy(&self.output[self.output.len().saturating_sub(200)..])
                ),
            }
        }
    }

    /// Reads output until at least `n` bytes have come.
    fn read_at_least(&mut self, n: usize) {
        while self.output.len() < n {
            match self.body() {
                Some(PtyOut::Output(bytes)) => self.output.extend(bytes),
                other => panic!("{other:?} after {} bytes", self.output.len()),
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

/// A client of `daemon` over a link that drops once `cut.at` bytes have
/// gone `cut.direction` from the client, and the thread serving it.
fn cut_client(
    daemon: &Daemon,
    cut: Cut,
) -> (
    Mux,
    SessionToken,
    thread::JoinHandle<Result<SessionToken, fe_remote_proto::HandshakeError>>,
) {
    let (ours, theirs) = testing::cut(Latency::one_way(Duration::ZERO), cut).unwrap();
    let serving = daemon.clone();
    let served = thread::spawn(move || serving.serve(theirs));
    let (client, welcome) = common::handshake(ours, client_config(), None).unwrap();
    (client, welcome.session, served)
}

/// Waits for the daemon to see `token`'s link go.
fn wait_detached(daemon: &Daemon, token: SessionToken) {
    assert!(
        wait_within(daemon, WAIT_LIMIT, |s| s
            .session(token)
            .is_some_and(|s| !s.attached)),
        "the session never lost its link: {:?}",
        daemon.snapshot()
    );
}

/// Resumes `token` on a new link with `ptys`' offsets, and takes each up
/// on it as the `Welcome` says.
fn resume(daemon: &Daemon, token: SessionToken, ptys: &[&Pty]) -> (Mux, Vec<StreamResume>) {
    let streams = ptys.iter().map(|p| p.stream.handle().offset()).collect();
    let resume = Resume {
        session: token,
        streams,
    };
    let (client, welcome, _served) = serve_client(daemon, Some(resume));
    assert_eq!(welcome.session, token, "a fresh session, not the old one");
    for pty in ptys {
        let answer = (welcome.streams.iter())
            .find(|s| s.chan() == pty.chan())
            .unwrap_or_else(|| panic!("no answer for {}: {:?}", pty.chan(), welcome.streams));
        client.resume(&pty.stream.handle(), *answer).unwrap();
    }
    (client, welcome.streams)
}

/// Whether `pid` is still a process (a zombie counts).
fn alive(pid: u32) -> bool {
    // SAFETY: kill with signal 0 only checks.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn wait_gone(pid: u32) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while alive(pid) {
        assert!(Instant::now() < deadline, "the shell {pid} is still there");
        thread::sleep(Duration::from_millis(5));
    }
}

/// A FIFO in `dir`, and what a shell writes to it, as a receiver with a
/// deadline: the shell's trap says what signal it got through it.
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

/// What `seq 1 n` writes.
fn seq(n: u32) -> String {
    (1..=n).map(|i| format!("{i}\n")).collect()
}

#[test]
fn output_cut_inside_a_frame_arrives_exactly_once_on_resume() {
    // Odd offsets well inside the output's frames, which are a pty read
    // (a few KiB) each.
    for at in [60_007, 150_011] {
        let host = Host::new();
        let (daemon, _clock) = claim_daemon(&host, Config::default());
        let (_dir, cwd) = folder();
        let cut = Cut {
            direction: Direction::In,
            at,
        };
        let (client, token, served) = cut_client(&daemon, cut);
        let script = "stty -onlcr -echo; echo start; seq 1 60000; echo done; read x; exit 7";
        let mut pty = open(&client, resumable(script, &cwd));
        assert_eq!(daemon.snapshot().session(token).unwrap().ptys, [pty.chan()]);
        // Some read on the first link, the rest after the cut.
        pty.read_at_least(20_000);
        client.wait_lost();
        assert_eq!(served.join().unwrap().unwrap(), token);
        wait_detached(&daemon, token);
        assert!(alive(pty.pid), "the shell went with the link");

        let (_client, streams) = resume(&daemon, token, &[&pty]);
        assert!(
            matches!(streams[..], [StreamResume::From(o)] if o.chan == pty.chan()),
            "{streams:?}"
        );
        pty.read_until("done\n");
        pty.type_in("bye\n");
        assert_eq!(pty.exit(), Some(7));
        assert!(pty.gaps.is_empty(), "{:?}", pty.gaps);
        let expected = format!("start\n{}done\n", seq(60000));
        assert!(
            pty.output == expected.as_bytes(),
            "cut at {at}: {} bytes came, {} were written; they differ from byte {}",
            pty.output.len(),
            expected.len(),
            (pty.output.iter().zip(expected.as_bytes()))
                .position(|(a, b)| a != b)
                .unwrap_or(pty.output.len().min(expected.len()))
        );
    }
}

#[test]
fn input_cut_inside_a_frame_reaches_the_shell_exactly_once_on_resume() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (_dir, cwd) = folder();
    let cut = Cut {
        direction: Direction::Out,
        at: 12_007,
    };
    let (client, token, served) = cut_client(&daemon, cut);
    // `cat` gives back each line it reads, once.
    let mut pty = open(
        &client,
        resumable("stty -onlcr -echo; echo ready; cat; exit 3", &cwd),
    );
    pty.read_until("ready\n");
    pty.output.clear();
    let typed: String = (0..3000).map(|i| format!("line {i}\n")).collect();
    for piece in typed.as_bytes().chunks(997) {
        pty.send(PtyIn::Input(piece.to_vec()));
    }
    client.wait_lost();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);

    let (_client, streams) = resume(&daemon, token, &[&pty]);
    assert!(
        matches!(streams[..], [StreamResume::From(_)]),
        "{streams:?}"
    );
    pty.read_until("line 2999\n");
    // End of input, at the start of a line.
    pty.type_in("\x04");
    assert_eq!(pty.exit(), Some(3));
    assert!(
        pty.output == typed.as_bytes(),
        "{} bytes came back of the {} typed",
        pty.output.len(),
        typed.len()
    );
}

#[test]
fn output_past_the_cap_while_detached_resumes_with_a_gap_and_a_resize_redraws() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (_dir, cwd) = folder();
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let written = cwd.join("written");
    let script = format!(
        "stty -onlcr -echo; trap 'echo WINCHED' WINCH; echo ready; read x; \
         head -c 2000000 /dev/zero | tr '\\0' a; echo; : > {}; \
         while :; do sleep 0.05; done",
        written.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready\n");
    pty.type_in("go\n");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);
    let deadline = Instant::now() + WAIT_LIMIT;
    while !common::exists(&written) {
        assert!(Instant::now() < deadline, "the program never wrote it all");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!pty.seen("WINCHED"));

    let (_client, streams) = resume(&daemon, token, &[&pty]);
    let [StreamResume::Gap { lost, .. }] = streams[..] else {
        panic!("{streams:?}");
    };
    assert!(lost > 0);
    // What came before the gap is all read; the gap comes first.
    match pty.body() {
        Some(PtyOut::Output(bytes)) => pty.output.extend(bytes),
        other => panic!("{other:?} after the gap"),
    }
    assert_eq!(pty.gaps, [lost]);
    // The client's resize to the size the pty has already.
    pty.send(PtyIn::Resize(SIZE));
    pty.read_until("WINCHED");
}

#[test]
fn a_detached_pty_runs_through_the_grace_and_is_terminated_with_the_session() {
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let script = format!(
        "trap 'echo term > {}; exit 0' TERM; echo ready; while :; do sleep 0.05; done",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace - Duration::from_secs(1));
    assert!(daemon.settle());
    assert!(alive(pty.pid), "the shell went before the grace ended");
    let held = daemon.snapshot();
    assert_eq!(held.session(token).unwrap().ptys, [pty.chan()], "{held:?}");
    assert!(heard.try_recv().is_err());

    clock.advance(Duration::from_secs(1));
    assert!(daemon.settle());
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "term\n");
    // The shell that went at the TERM stays unreaped, holding its group's
    // id, until the KILL.
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(pty.pid);
    assert!(
        wait_within(daemon, WAIT_LIMIT, |s| s
            .torn_down
            .iter()
            .any(|t| t.session == token)),
        "{:?}",
        daemon.snapshot()
    );
}

#[test]
fn a_detached_pty_that_ignores_term_is_killed_after_the_wait() {
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (_dir, cwd) = folder();
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let mut pty = open(
        &client,
        resumable(
            "trap '' TERM; echo ready; while :; do sleep 0.05; done",
            &cwd,
        ),
    );
    pty.read_until("ready");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace);
    assert!(daemon.settle());
    assert_eq!(daemon.snapshot().ending, [token]);
    assert!(alive(pty.pid), "the TERM it ignores ended it");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(pty.pid);
}

#[test]
fn a_kept_pty_the_resume_doesnt_list_is_hung_up() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo ready; while :; do sleep 0.05; done",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);
    assert!(heard.try_recv().is_err(), "hung up with the link");

    let (_client, streams) = resume(&daemon, token, &[]);
    assert!(streams.is_empty(), "{streams:?}");
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
    // It goes from the session once its shell has.
    assert!(
        wait_within(&daemon, WAIT_LIMIT, |s| s
            .session(token)
            .is_some_and(|s| s.ptys.is_empty() && s.leaving == 0)),
        "the session still keeps the hung-up pty: {:?}",
        daemon.snapshot()
    );
}

#[test]
fn a_hung_up_pty_that_runs_on_isnt_answered_when_a_new_pty_has_its_channel() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (_dir, cwd) = folder();
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let mut old = open(
        &client,
        resumable(
            "trap '' HUP; echo ready; while :; do sleep 0.05; done",
            &cwd,
        ),
    );
    old.read_until("ready");
    let _kill = KillOnDrop(old.pid);
    let chan = old.chan();
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);

    // The resume lets the old pty go; its shell ignores the hang-up.
    let (second, streams) = resume(&daemon, token, &[]);
    assert!(streams.is_empty(), "{streams:?}");
    thread::sleep(Duration::from_millis(200));
    assert!(alive(old.pid), "the shell went at the hang-up it ignores");
    let mut new = open(
        &second,
        resumable(
            "echo ready; while read line; do echo \"got $line\"; done",
            &cwd,
        ),
    );
    new.read_until("ready");
    assert_eq!(new.chan(), chan, "the new pty took another channel");
    let held = daemon.snapshot();
    let session = held.session(token).unwrap();
    assert_eq!(session.ptys, [chan], "{held:?}");
    assert_eq!(session.leaving, 1, "{held:?}");
    second.close();
    wait_detached(&daemon, token);

    // Only the new pty is answered, and it's the one the channel reaches.
    let (_third, streams) = resume(&daemon, token, &[&new]);
    assert_eq!(streams.len(), 1, "{streams:?}");
    new.type_in("there\n");
    new.read_until("got there");
}

#[test]
fn a_closed_resumable_pty_whose_shell_ignores_the_hang_up_is_torn_down_with_its_session() {
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    // Ignores the hang-up, and says it got the TERM but goes on.
    let script = format!(
        "trap '' HUP; trap 'echo term > {}' TERM; echo ready; while :; do sleep 0.05; done",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    let shell = pty.pid;
    let _kill = KillOnDrop(shell);
    // The client is done with it: the shell has its hang-up, and ignores it.
    drop(pty);
    thread::sleep(Duration::from_millis(300));
    assert!(alive(shell), "the shell went at the hang-up it ignores");
    let held = daemon.snapshot();
    let session = held.session(token).unwrap();
    assert!(
        session.ptys.is_empty(),
        "a closed pty is resumable: {held:?}"
    );
    assert_eq!(
        session.leaving, 1,
        "the session let go of a pty whose shell runs on: {held:?}"
    );
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace);
    assert!(daemon.settle());
    assert_eq!(
        heard.recv_timeout(WAIT_LIMIT).ok().as_deref(),
        Some("term\n"),
        "the closed pty's shell never got the session's TERM"
    );
    assert!(alive(shell), "the shell went at the TERM it ignores");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(shell);
}

#[test]
fn a_plain_pty_still_belongs_to_its_link() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, served) = serve_client(&daemon, None);
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo ready; while :; do sleep 0.05; done",
        said.display()
    );
    let mut reply = client
        .request(
            chan::CONTROL,
            &ControlOp::Open(OpenTarget::Pty(PtyOpen {
                resumable: false,
                ..resumable(&script, &cwd)
            })),
        )
        .unwrap();
    let opened: Opened = match reply.recv() {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        other => panic!("the Open got {other:?}"),
    };
    let mut stream = client.stream(opened.chan).unwrap();
    // Its trap is set once it says so: a hang-up before that would end it
    // unheard.
    let mut output = Vec::new();
    while !output.windows(5).any(|w| w == b"ready") {
        match stream.recv() {
            Some(Event::Data(body)) => match stream.decode(&body).unwrap() {
                PtyOut::Started { .. } => {}
                PtyOut::Output(bytes) => output.extend(bytes),
                other => panic!("{other:?} before it was ready"),
            },
            other => panic!("{other:?} before it was ready"),
        }
    }
    assert!(
        daemon
            .snapshot()
            .session(welcome.session)
            .unwrap()
            .ptys
            .is_empty()
    );
    client.close();
    served.join().unwrap().unwrap();
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
    let held = daemon.snapshot();
    assert!(!held.session(welcome.session).unwrap().attached, "{held:?}");
}

/// SIGKILLs a process the test started indirectly, whatever its outcome.
struct KillOnDrop(u32);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        // SAFETY: kill has no memory preconditions.
        unsafe { libc::kill(self.0 as libc::pid_t, libc::SIGKILL) };
    }
}

#[test]
fn a_group_member_that_outlives_its_shell_gets_the_kill() {
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let child = cwd.join("child");
    // The shell goes at the TERM; the member it started ignores both the
    // TERM and the hang-up its shell's exit gives the pty's group.
    let script = format!(
        "sh -c \"trap '' TERM HUP; echo \\$\\$ > {child}; while :; do sleep 0.05; done\" & \
         trap 'echo term > {said}; exit 0' TERM; \
         while [ ! -s {child} ]; do sleep 0.01; done; echo ready; wait",
        child = child.display(),
        said = said.display()
    );
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    let member: u32 = std::fs::read_to_string(&child)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _kill = KillOnDrop(member);
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace);
    assert!(daemon.settle());
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "term\n");
    assert!(alive(member), "the member went at the TERM it ignores");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(member);
    wait_gone(pty.pid);
}

#[cfg(target_os = "linux")]
#[test]
fn a_shell_held_through_failed_polls_is_reaped_only_after_the_kill() {
    struct Healed;
    impl Drop for Healed {
        fn drop(&mut self) {
            tenmoku_server::testing::fail_pty_hold_polls(0);
        }
    }
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let child = cwd.join("child");
    // The shell goes at the TERM; the member it started ignores both the
    // TERM and the hang-up.
    let script = format!(
        "sh -c \"trap '' TERM HUP; echo \\$\\$ > {child}; while :; do sleep 0.05; done\" & \
         trap 'echo term > {said}; exit 0' TERM; \
         while [ ! -s {child} ]; do sleep 0.01; done; echo ready; wait",
        child = child.display(),
        said = said.display()
    );
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    let member: u32 = std::fs::read_to_string(&child)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _kill = KillOnDrop(member);
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    // Every wait of the pty's hold fails from here on.
    let _healed = Healed;
    tenmoku_server::testing::fail_pty_hold_polls(usize::MAX);
    clock.advance(grace);
    assert!(daemon.settle());
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "term\n");
    let deadline = Instant::now() + WAIT_LIMIT;
    while state(pty.pid) != Some('Z') {
        assert!(
            Instant::now() < deadline,
            "the terminated shell {} is {:?}, not a zombie",
            pty.pid,
            state(pty.pid)
        );
        thread::sleep(Duration::from_millis(5));
    }
    // Through several failed waits, the shell stays unreaped for the KILL.
    thread::sleep(Duration::from_millis(400));
    assert_eq!(
        state(pty.pid),
        Some('Z'),
        "a failed poll let the shell be reaped before the KILL"
    );
    assert!(alive(member), "the member went at the TERM it ignores");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(member);
    wait_gone(pty.pid);
}

#[test]
fn a_resumable_pty_whose_loop_fails_ends_its_channel_and_hangs_up() {
    struct Healed;
    impl Drop for Healed {
        fn drop(&mut self) {
            tenmoku_server::testing::fail_pty_pump_polls(0);
        }
    }
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, _served) = serve_client(&daemon, None);
    let script = format!(
        "trap 'echo hup > {}; exit 0' HUP; echo ready; while :; do sleep 0.05; done",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    let _healed = Healed;
    tenmoku_server::testing::fail_pty_pump_polls(1);
    // Wakes the loop, whose next wait fails.
    pty.type_in("x");
    loop {
        match pty.next() {
            Some(StreamEvent::Data(_) | StreamEvent::Gap(_)) => {}
            Some(StreamEvent::End(Status::Error(_))) => break,
            other => panic!("the failed pty's channel got {other:?}"),
        }
    }
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
    assert!(
        wait_within(&daemon, WAIT_LIMIT, |s| s
            .session(welcome.session)
            .is_some_and(|s| s.ptys.is_empty() && s.leaving == 0)),
        "the session still keeps the failed pty: {:?}",
        daemon.snapshot()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn an_open_whose_answer_fails_after_its_session_is_terminated_holds_the_shell_for_the_kill() {
    struct Resumed;
    impl Drop for Resumed {
        fn drop(&mut self) {
            tenmoku_server::testing::pause_kept_ptys(false);
        }
    }
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (shell, child, ready) = (cwd.join("shell"), cwd.join("child"), cwd.join("ready"));
    let script = format!(
        "echo $$ > {shell}; \
         sh -c \"trap '' TERM HUP; echo \\$\\$ > {child}; while :; do sleep 0.05; done\" & \
         trap 'echo term > {said}; exit 0' TERM; \
         while [ ! -s {child} ]; do sleep 0.01; done; echo up > {ready}; wait",
        shell = shell.display(),
        child = child.display(),
        ready = ready.display(),
        said = said.display()
    );
    let pid = |path: &Path| -> u32 {
        std::fs::read_to_string(path)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    let _resumed = Resumed;
    tenmoku_server::testing::pause_kept_ptys(true);
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let _reply = client
        .request(
            chan::CONTROL,
            &ControlOp::Open(OpenTarget::Pty(resumable(&script, &cwd))),
        )
        .unwrap();
    // The session keeps the pty, and its Open waits to answer.
    let deadline = Instant::now() + WAIT_LIMIT;
    while tenmoku_server::testing::kept_ptys_paused() == 0
        || !std::fs::read_to_string(&ready).is_ok_and(|s| !s.is_empty())
    {
        assert!(Instant::now() < deadline, "the Open never paused");
        thread::sleep(Duration::from_millis(5));
    }
    let (shell, member) = (pid(&shell), pid(&child));
    let _kill = KillOnDrop(member);
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace);
    assert!(daemon.settle());
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "term\n");
    let deadline = Instant::now() + WAIT_LIMIT;
    while state(shell) != Some('Z') {
        assert!(Instant::now() < deadline, "the shell {shell} never exited");
        thread::sleep(Duration::from_millis(5));
    }
    // The Open's answer can't reach the client now.
    tenmoku_server::testing::pause_kept_ptys(false);
    thread::sleep(Duration::from_millis(400));
    assert_eq!(
        state(shell),
        Some('Z'),
        "the failed Open let the shell be reaped before the KILL"
    );
    assert!(alive(member), "the member went at the TERM it ignores");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(member);
    wait_gone(shell);
}

/// A process's state letter from /proc: `Z` for a zombie.
#[cfg(target_os = "linux")]
fn state(pid: u32) -> Option<char> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // After the command's closing parenthesis, which may hold spaces.
    stat[stat.rfind(')')? + 1..].trim_start().chars().next()
}

#[cfg(target_os = "linux")]
#[test]
fn a_member_left_by_a_shell_that_exited_before_the_grace_ends_gets_the_kill() {
    let host = Host::new();
    let grace = Duration::from_secs(60);
    let running = run_daemon(
        &host,
        Config {
            grace,
            ..Config::default()
        },
    );
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let child = cwd.join("child");
    let go = cwd.join("go");
    // The shell leaves a member that ignores the TERM and the hang-up, and
    // exits while the client is away, long before the grace ends.
    let script = format!(
        "sh -c \"trap '' TERM HUP; echo \\$\\$ > {child}; while :; do sleep 0.05; done\" & \
         while [ ! -s {child} ]; do sleep 0.01; done; echo ready; \
         while [ ! -e {go} ]; do sleep 0.01; done; echo exiting > {said}; exit 0",
        child = child.display(),
        go = go.display(),
        said = said.display()
    );
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    let member: u32 = std::fs::read_to_string(&child)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _kill = KillOnDrop(member);
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    std::fs::write(&go, "").unwrap();
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "exiting\n");
    // The shell stays a zombie, holding its group's id for the KILL.
    let deadline = Instant::now() + WAIT_LIMIT;
    while state(pty.pid) != Some('Z') {
        assert!(
            Instant::now() < deadline,
            "the exited shell {} is {:?}, not a zombie",
            pty.pid,
            state(pty.pid)
        );
        thread::sleep(Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(state(pty.pid), Some('Z'), "the exited shell was reaped");

    clock.advance(grace);
    assert!(daemon.settle());
    thread::sleep(Duration::from_millis(100));
    assert!(alive(member), "the member went at the TERM it ignores");
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(member);
    wait_gone(pty.pid);
}

#[test]
fn closing_a_resumable_pty_whose_input_is_full_hangs_its_shell_up() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, _welcome, _served) = serve_client(&daemon, None);
    // Reads none of its input, with the pty raw so the input fills it.
    let script = format!(
        "stty raw -echo; trap 'kill $!; echo hup > {}; exit 0' HUP; sleep 1000 & echo ready; wait",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    // Input until the host takes no more: its hold is full.
    let chunk = vec![b'x'; fe_remote_proto::PTY_BYTES];
    let deadline = Instant::now() + WAIT_LIMIT;
    let mut progress = Instant::now();
    while progress.elapsed() < Duration::from_millis(500) {
        assert!(
            Instant::now() < deadline,
            "the host never stopped taking input"
        );
        match pty.stream.try_send(&PtyIn::Input(chunk.clone())) {
            Ok(()) => progress = Instant::now(),
            Err(fe_remote_proto::MuxError::Full(_)) => thread::sleep(Duration::from_millis(5)),
            Err(e) => panic!("{e}"),
        }
    }

    drop(pty);
    assert_eq!(heard.recv_timeout(WAIT_LIMIT).unwrap(), "hup\n");
}

#[test]
fn a_resume_whose_handshake_fails_lets_go_of_no_pty() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (dir, cwd) = folder();
    let (said, heard) = fifo(dir.path());
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let script = format!(
        "stty -onlcr -echo; trap 'echo hup > {}; exit 0' HUP; echo ready; \
         while read line; do echo \"got $line\"; done",
        said.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);

    // A resume that lists none of the ptys, whose link fails to start once
    // the Hello is taken.
    let (client_end, server_end) = fe_remote_proto::Link::pipe().unwrap();
    let serving = daemon.clone();
    let failing = thread::spawn(move || {
        testing::fail_mux_threads_after(0);
        serving.serve(server_end)
    });
    let attempt = common::handshake(
        client_end,
        client_config(),
        Some(Resume {
            session: token,
            streams: Vec::new(),
        }),
    );
    assert!(
        failing.join().unwrap().is_err(),
        "the handshake went through"
    );
    drop(attempt);
    wait_detached(&daemon, token);
    assert_eq!(daemon.snapshot().session(token).unwrap().ptys, [pty.chan()]);
    assert!(heard.try_recv().is_err(), "the failed resume hung it up");

    let (_client, streams) = resume(&daemon, token, &[&pty]);
    assert!(
        matches!(streams[..], [StreamResume::From(_)]),
        "{streams:?}"
    );
    pty.type_in("hi\n");
    pty.read_until("got hi\n");
    assert!(heard.try_recv().is_err());
}

#[test]
fn replayed_resize_leaves_the_owed_redraw() {
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (_dir, cwd) = folder();
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let written = cwd.join("written");
    let script = format!(
        "stty -onlcr -echo; n=0; trap 'n=$((n+1)); echo WINCH$n' WINCH; echo ready; read x; \
         head -c 2000000 /dev/zero | tr '\\0' a; echo; : > {}; \
         while :; do sleep 0.05; done",
        written.display()
    );
    let mut pty = open(&client, resumable(&script, &cwd));
    pty.read_until("ready\n");
    pty.type_in("go\n");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);
    let deadline = Instant::now() + WAIT_LIMIT;
    while !common::exists(&written) {
        assert!(Instant::now() < deadline, "the program never wrote it all");
        thread::sleep(Duration::from_millis(5));
    }

    let (_client, streams) = resume(&daemon, token, &[&pty]);
    let [StreamResume::Gap { lost, .. }] = streams[..] else {
        panic!("{streams:?}");
    };
    assert!(lost > 0);
    match pty.body() {
        Some(PtyOut::Output(bytes)) => pty.output.extend(bytes),
        other => panic!("{other:?} after the gap"),
    }
    // A resize the client sent before the cut, replayed: it changes the
    // size, so it only sets it.
    let other = PtySize {
        rows: SIZE.rows + 3,
        ..SIZE
    };
    pty.send(PtyIn::Resize(other));
    pty.read_until("WINCH1");
    // The redraw is still owed: the next resize to this size toggles it.
    pty.send(PtyIn::Resize(other));
    pty.read_until("WINCH2");
}
