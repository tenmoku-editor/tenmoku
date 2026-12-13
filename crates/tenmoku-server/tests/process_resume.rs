//! A session keeps its programs' resumable channels through the grace
//! (D § 3, § 7): a program whose link drops keeps running, its stdout and
//! stderr read on for the client, and the session's next link resumes each
//! channel from the client's `recv_next`, so the bytes either side gets are
//! the bytes the other sent, wherever the cut fell. Past the 8 MiB cap the
//! resume answers with a `Gap` of exactly the bytes lost, and the program
//! runs on. A grace that ends ends the programs with the session, and a
//! client that comes back after it gets a fresh session: no resume, no
//! `Gap`. Every test runs under a watchdog; none sleeps but to wait for a
//! file or a pid.

#![cfg(unix)]

mod common;

use common::{Host, claim_daemon, client_config, run_daemon, serve_client, wait_within};
use fe_remote_proto::testing::{self, Cut, Direction, Latency, watchdog};
use fe_remote_proto::{
    CHUNK, ControlOp, Event, Mux, OpenTarget, Opened, ProcOpen, ProcStarted, ProcStderr, ProcStdio,
    ProcessData, ProcessOp, ResumableStream, Resume, SessionToken, Status, StreamEvent,
    StreamResume, chan,
};
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::ExitStatus;
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};
use tenmoku_server::{Config, Daemon, TERM_WAIT};

/// How long a wait may take: far past anything a passing run needs.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// What the client keeps of its own input while the link is down.
const CLIENT_CAP: usize = 64 * 1024;

/// The server's cap on each stream (D § 3).
const KEPT: usize = 8 << 20;

/// `Open{Process}` of `script` in `sh`, its channels resumable.
fn resumable(script: &str, stdio: ProcStdio) -> ProcOpen {
    ProcOpen {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        cwd: "/".into(),
        stdio,
        resumable: true,
    }
}

const ALL_PIPED: ProcStdio = ProcStdio {
    stdin: true,
    stdout: true,
    stderr: ProcStderr::Piped,
};

const IN_OUT: ProcStdio = ProcStdio {
    stdin: true,
    stdout: true,
    stderr: ProcStderr::Null,
};

/// One of a program's resumable channels at the client, and what has come
/// on it.
struct Channel {
    stream: ResumableStream,
    bytes: Vec<u8>,
    /// Where each `Gap` came in `bytes`, and how many it said were lost.
    gaps: Vec<(usize, u64)>,
    ended: bool,
}

impl Channel {
    fn new(stream: ResumableStream) -> Channel {
        Channel {
            stream,
            bytes: Vec::new(),
            gaps: Vec::new(),
            ended: false,
        }
    }

    fn chan(&self) -> u16 {
        self.stream.chan()
    }

    /// Reads one event: false once the host's direction has ended `Ok`.
    fn read(&mut self) -> bool {
        let event = self.stream.recv();
        self.take(event)
    }

    /// Takes what has come already, waiting for nothing: on a lost link,
    /// the whole frames that arrived before the cut.
    fn read_ready(&mut self) {
        let mut cx = Context::from_waker(Waker::noop());
        while let Poll::Ready(event) = self.stream.poll_recv(&mut cx) {
            if !self.take(event) {
                return;
            }
        }
    }

    fn take(&mut self, event: Option<StreamEvent>) -> bool {
        match event {
            Some(StreamEvent::Data(bytes)) => self.bytes.extend(bytes),
            Some(StreamEvent::Gap(lost)) => self.gaps.push((self.bytes.len(), lost)),
            Some(StreamEvent::End(Status::Ok)) => self.ended = true,
            other => panic!("channel {} got {other:?}", self.chan()),
        }
        !self.ended
    }

    fn seen(&self, text: &str) -> bool {
        (self.bytes.windows(text.len())).any(|w| w == text.as_bytes())
    }

    fn read_until(&mut self, text: &str) {
        while !self.seen(text) {
            assert!(self.read(), "channel {} ended before {text:?}", self.chan());
        }
    }

    fn read_to_end(&mut self) {
        while self.read() {}
    }
}

/// A resumable program at the client.
struct Program {
    main: Channel,
    stderr: Option<Channel>,
    started: ProcStarted,
}

impl Program {
    fn channels(&self) -> Vec<&ResumableStream> {
        std::iter::once(&self.main)
            .chain(&self.stderr)
            .map(|c| &c.stream)
            .collect()
    }
}

/// Opens `open` on `client`, and takes its channels up as resumable.
fn open(client: &Mux, open: ProcOpen) -> Program {
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Process(open)))
        .unwrap();
    let opened: Opened = match reply.recv() {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        other => panic!("the Open got {other:?}"),
    };
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    let mut main = client.resumable(opened.chan, CLIENT_CAP).unwrap();
    let started: ProcStarted = match main.recv() {
        Some(StreamEvent::Data(body)) => main.decode(&body).unwrap(),
        other => panic!("the program's channel began with {other:?}"),
    };
    let stderr =
        (started.stderr).map(|chan| Channel::new(client.resumable(chan, CLIENT_CAP).unwrap()));
    Program {
        main: Channel::new(main),
        stderr,
        started,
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

/// Resumes `token` on a new link with `streams`' offsets, and takes each up
/// on it as the `Welcome` says.
fn resume(
    daemon: &Daemon,
    token: SessionToken,
    streams: &[&ResumableStream],
) -> (Mux, Vec<StreamResume>) {
    let offsets = streams.iter().map(|s| s.handle().offset()).collect();
    let resume = Resume {
        session: token,
        streams: offsets,
    };
    let (client, welcome, _served) = serve_client(daemon, Some(resume));
    assert_eq!(welcome.session, token, "a fresh session, not the old one");
    for stream in streams {
        let answer = (welcome.streams.iter())
            .find(|s| s.chan() == stream.chan())
            .unwrap_or_else(|| panic!("no answer for {}: {:?}", stream.chan(), welcome.streams));
        client.resume(&stream.handle(), *answer).unwrap();
    }
    (client, welcome.streams)
}

/// `op`'s exit status, asked on channel 5.
fn status(client: &Mux, op: &ProcessOp) -> ExitStatus {
    let mut reply = client.request(chan::PROCESS, op).unwrap();
    match reply.recv() {
        Some(Event::Data(body)) => match reply.decode(&body).unwrap() {
            ProcessData::Status(status) => ExitStatus::from_raw(status.0),
            other => panic!("{op:?} got {other:?}"),
        },
        other => panic!("{op:?} got {other:?}"),
    }
}

/// Whether `pid` is still a process (a zombie counts).
fn alive(pid: u32) -> bool {
    // SAFETY: kill with signal 0 only checks.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn wait_gone(pid: u32) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while alive(pid) {
        assert!(
            Instant::now() < deadline,
            "the program {pid} is still there"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !common::exists(path) {
        assert!(
            Instant::now() < deadline,
            "the program never wrote {path:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// What `seq -f %.0f 1 n` writes (macOS's plain `seq` writes `1e+06` from
/// a million on).
fn seq(n: u32) -> String {
    (1..=n).map(|i| format!("{i}\n")).collect()
}

/// Where `got` and `expected` first differ, for a failure's message.
fn differ(got: &[u8], expected: &[u8]) -> usize {
    (got.iter().zip(expected))
        .position(|(a, b)| a != b)
        .unwrap_or(got.len().min(expected.len()))
}

#[test]
fn output_cut_inside_a_frame_resumes_on_stdout_and_stderr_exactly_once() {
    let _hung = watchdog();
    // Odd offsets well inside the output's frames, which are a pipe read
    // (up to a chunk) each.
    for at in [60_007, 150_011] {
        let host = Host::new();
        let (daemon, _clock) = claim_daemon(&host, Config::default());
        let cut = Cut {
            direction: Direction::In,
            at,
        };
        let (client, token, served) = cut_client(&daemon, cut);
        // It writes nothing until the client has both its channels, so the
        // cut can't come first.
        let script = "read x; seq 1 40000; seq 1 30000 >&2; echo done; read x; exit 7";
        let mut program = open(&client, resumable(script, ALL_PIPED));
        let mut channels = daemon
            .snapshot()
            .session(token)
            .unwrap()
            .process_channels
            .clone();
        channels.sort_unstable();
        let mut expected_channels: Vec<u16> = program.channels().iter().map(|s| s.chan()).collect();
        expected_channels.sort_unstable();
        assert_eq!(channels, expected_channels);
        program.main.stream.send_bytes(b"go\n").unwrap();
        client.wait_lost();
        // What came whole before the cut is read on the first link, the
        // rest after the resume. Its first frame may be a whole pipe's
        // read, cut, and then nothing is.
        program.main.read_ready();
        assert_eq!(served.join().unwrap().unwrap(), token);
        wait_detached(&daemon, token);
        assert!(alive(program.started.pid), "the program went with the link");

        let (client, streams) = resume(&daemon, token, &program.channels());
        assert!(
            (streams.iter()).all(|s| matches!(s, StreamResume::From(_))),
            "{streams:?}"
        );
        program.main.read_until("done\n");
        let stderr = program.stderr.as_mut().unwrap();
        stderr.read_until("30000\n");
        program.main.stream.send_bytes(b"bye\n").unwrap();
        program.main.read_to_end();
        stderr.read_to_end();
        let id = program.started.id;
        assert_eq!(status(&client, &ProcessOp::Wait(id)).code(), Some(7));

        for (got, expected) in [
            (&program.main, format!("{}done\n", seq(40000))),
            (&*stderr, seq(30000)),
        ] {
            assert!(got.gaps.is_empty(), "{:?}", got.gaps);
            assert!(
                got.bytes == expected.as_bytes(),
                "cut at {at}: {} bytes came on channel {}, {} were written; they differ from byte {}",
                got.bytes.len(),
                got.chan(),
                expected.len(),
                differ(&got.bytes, expected.as_bytes())
            );
        }
    }
}

#[test]
fn input_cut_inside_a_frame_reaches_stdin_exactly_once_on_resume() {
    let _hung = watchdog();
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let cut = Cut {
        direction: Direction::Out,
        at: 12_007,
    };
    let (client, token, served) = cut_client(&daemon, cut);
    // `cat` gives back each line it reads, once.
    let mut program = open(&client, resumable("echo ready; cat; exit 3", IN_OUT));
    program.main.read_until("ready\n");
    let typed: String = (0..3000).map(|i| format!("line {i}\n")).collect();
    for piece in typed.as_bytes().chunks(997) {
        program.main.stream.send_bytes(piece).unwrap();
    }
    client.wait_lost();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);

    let (client, streams) = resume(&daemon, token, &program.channels());
    assert!(
        matches!(streams[..], [StreamResume::From(_)]),
        "{streams:?}"
    );
    // The end of its input, after all of it.
    program.main.stream.end(Status::Ok).unwrap();
    program.main.read_to_end();
    assert_eq!(
        status(&client, &ProcessOp::Wait(program.started.id)).code(),
        Some(3)
    );
    let expected = format!("ready\n{typed}");
    assert!(
        program.main.bytes == expected.as_bytes(),
        "{} bytes came back of the {} expected; they differ from byte {}",
        program.main.bytes.len(),
        expected.len(),
        differ(&program.main.bytes, expected.as_bytes())
    );
}

#[test]
fn output_past_the_cap_while_detached_resumes_with_a_gap_and_the_program_runs_on() {
    let _hung = watchdog();
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let dir = tempfile::tempdir().unwrap();
    let written = dir.path().join("written");
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    // Over 10 MiB once the client has gone, then it waits for more input.
    let n = 1_500_000;
    let script = format!(
        "echo ready; read x; seq -f %.0f 1 {n}; : > '{}'; read y; echo after; exit 4",
        written.display()
    );
    let mut program = open(&client, resumable(&script, IN_OUT));
    program.main.read_until("ready\n");
    program.main.stream.send_bytes(b"go\n").unwrap();
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);
    wait_for_file(&written);
    assert!(alive(program.started.pid));

    let (client, streams) = resume(&daemon, token, &program.channels());
    let [StreamResume::Gap { lost, .. }] = streams[..] else {
        panic!("{streams:?}");
    };
    assert!(lost > 0);
    // It runs on: what it's sent now, it answers.
    assert!(
        alive(program.started.pid),
        "the program went with the overflow"
    );
    program.main.stream.send_bytes(b"more\n").unwrap();
    program.main.read_to_end();
    assert_eq!(
        status(&client, &ProcessOp::Wait(program.started.id)).code(),
        Some(4)
    );
    // Every byte but the lost ones, once and in order, the gap where they
    // were.
    let got = &program.main;
    let [(at, gap)] = got.gaps[..] else {
        panic!("{:?}", got.gaps);
    };
    assert_eq!(gap, lost);
    let expected = format!("ready\n{}after\n", seq(n));
    let expected = expected.as_bytes();
    // The cap, and what the pipe and the read held past it.
    assert!(
        got.bytes.len() - at <= KEPT + 2 * CHUNK,
        "{} bytes came after the gap",
        got.bytes.len() - at
    );
    let resumed_at = at + usize::try_from(lost).unwrap();
    assert_eq!(
        got.bytes.len() + usize::try_from(lost).unwrap(),
        expected.len()
    );
    assert!(
        got.bytes[..at] == expected[..at],
        "before the gap, they differ from byte {}",
        differ(&got.bytes[..at], &expected[..at])
    );
    assert!(
        got.bytes[at..] == expected[resumed_at..],
        "after the gap at {at}, they differ from byte {}",
        at + differ(&got.bytes[at..], &expected[resumed_at..])
    );
}

#[test]
fn a_channel_the_resume_doesnt_list_is_let_go_and_its_program_runs_on() {
    let _hung = watchdog();
    let host = Host::new();
    let (daemon, _clock) = claim_daemon(&host, Config::default());
    let (client, welcome, served) = serve_client(&daemon, None);
    let token = welcome.session;
    let mut program = open(&client, resumable("echo ready; exec sleep 1000", IN_OUT));
    program.main.read_until("ready\n");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(&daemon, token);

    let (client, streams) = resume(&daemon, token, &[]);
    assert!(streams.is_empty(), "{streams:?}");
    assert!(
        wait_within(&daemon, WAIT_LIMIT, |s| s
            .session(token)
            .is_some_and(|s| s.process_channels.is_empty())),
        "{:?}",
        daemon.snapshot()
    );
    // The program is the session's, for the client to reap.
    assert!(alive(program.started.pid));
    let killed = status(&client, &ProcessOp::Kill(program.started.id));
    assert_eq!(killed.signal(), Some(libc::SIGKILL));
}

#[test]
fn a_detached_program_runs_through_the_grace_and_ends_with_the_session() {
    let _hung = watchdog();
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
    let (client, welcome, served) = serve_client(daemon, None);
    let token = welcome.session;
    // It writes on while detached, well under the cap.
    let mut program = open(
        &client,
        resumable(
            "echo ready; while :; do echo tick; sleep 0.05; done",
            IN_OUT,
        ),
    );
    program.main.read_until("ready\n");
    client.close();
    assert_eq!(served.join().unwrap().unwrap(), token);
    wait_detached(daemon, token);

    clock.advance(grace - Duration::from_secs(1));
    assert!(daemon.settle());
    assert!(
        alive(program.started.pid),
        "the program went before the grace ended"
    );
    let held = daemon.snapshot();
    let session = held.session(token).unwrap();
    assert_eq!(session.process_channels, [program.main.chan()], "{held:?}");

    clock.advance(Duration::from_secs(1));
    assert!(daemon.settle());
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    wait_gone(program.started.pid);
    assert!(
        wait_within(daemon, WAIT_LIMIT, |s| s
            .torn_down
            .iter()
            .any(|t| t.session == token)),
        "{:?}",
        daemon.snapshot()
    );

    // Too late: the client gets a fresh session, with nothing to resume
    // and no gap.
    let offsets = vec![program.main.stream.handle().offset()];
    let resume = Resume {
        session: token,
        streams: offsets,
    };
    let (_client, welcome, _served) = serve_client(daemon, Some(resume));
    assert_ne!(welcome.session, token);
    assert!(welcome.streams.is_empty(), "{:?}", welcome.streams);
    let fresh = daemon.snapshot();
    let session = fresh.session(welcome.session).unwrap();
    assert!(session.process_channels.is_empty(), "{fresh:?}");
    assert!(session.groups.is_empty(), "{fresh:?}");
}
