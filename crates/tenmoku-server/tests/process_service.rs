//! Programs on the host (D § 2.2, § 3, § 5): `Open{Process}` on channel 0
//! starts one on a dynamic channel of its own, whose stdin, stdout and
//! stderr are raw `Data`; channel 5 says how it exited, signals its group
//! and reaps it (TERM, then KILL, for a cancel), and it reaches one that
//! left its group as well; `which` and `login_path`
//! answer from the host's login shell, as fe-lsp's `LoginPath` finds it;
//! and a program belongs to its session, outliving a lost link and ending
//! with the session's teardown, a start that stalls holding up neither its
//! session nor another, and a teardown whose thread can't start reaping
//! them all the same. Every test runs under a watchdog; none sleeps.

#![cfg(unix)]

mod common;

use common::{Host, client_config, handshake, run_daemon};
use fe_host::{LocalProcess, ProcSpec, ProcessHost, ProcessIo};
use fe_remote_proto::testing::watchdog;
use fe_remote_proto::{
    ControlOp, Event, IoError, IoKind, Mux, OpenTarget, Opened, PathBytes, ProcId, ProcOpen,
    ProcSignal, ProcStarted, ProcStderr, ProcStdio, ProcessData, ProcessOp, Resume, Status, Stream,
    chan,
};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use tenmoku_server::{Config, HostShell, Hosts, TERM_WAIT, serve, socket_link};

/// Stdout piped, nothing else.
const OUT: ProcStdio = ProcStdio {
    stdin: false,
    stdout: true,
    stderr: ProcStderr::Null,
};

/// A session served in this process with `hosts`.
fn session_with(hosts: Hosts) -> Mux {
    let (client, server) = UnixStream::pair().unwrap();
    let server = socket_link(server).unwrap();
    let config = Config {
        hosts: Arc::new(move || hosts.clone()),
        ..Config::default()
    };
    thread::spawn(move || serve(server, config));
    handshake(socket_link(client).unwrap(), client_config(), None)
        .unwrap()
        .0
}

fn session() -> Mux {
    session_with(Hosts::local())
}

fn sh(script: &str, stdio: ProcStdio) -> ProcOpen {
    ProcOpen {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        cwd: "/".into(),
        stdio,
        resumable: false,
    }
}

/// A program a test started: its channel, and what its first body said.
struct Program {
    stream: Stream,
    started: ProcStarted,
}

/// `Open{Process}`: the program and its channel, or the host's error.
fn open(client: &Mux, open: ProcOpen) -> Result<Program, IoError> {
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Process(open)))
        .unwrap();
    let opened: Opened = match reply.recv() {
        Some(Event::Data(body)) => reply.decode(&body).unwrap(),
        Some(Event::End(Status::Error(e))) => return Err(e),
        other => panic!("the Open got {other:?}"),
    };
    assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
    let mut stream = client.stream(opened.chan).unwrap();
    let started = match stream.recv() {
        Some(Event::Data(body)) => stream.decode(&body).unwrap(),
        other => panic!("the program's channel began with {other:?}"),
    };
    Ok(Program { stream, started })
}

/// The raw bytes on `stream` up to its end, and how it ended.
fn read_to_end(stream: &mut Stream) -> (Vec<u8>, Status) {
    let mut bytes = Vec::new();
    loop {
        match stream.recv() {
            Some(Event::Data(body)) => bytes.extend(body),
            Some(Event::End(status)) => return (bytes, status),
            None => panic!("channel {} ended without an End", stream.chan()),
        }
    }
}

/// The raw bytes on `stream` up to and with the first line break.
fn read_line(stream: &mut Stream) -> String {
    let mut bytes = Vec::new();
    while !bytes.contains(&b'\n') {
        match stream.recv() {
            Some(Event::Data(body)) => bytes.extend(body),
            other => panic!("the line {bytes:?} ended with {other:?}"),
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// Sends `op` on channel 5: its one body, or how it ended without one.
fn ask(client: &Mux, op: &ProcessOp) -> Result<ProcessData, Status> {
    let mut reply = client.request(chan::PROCESS, op).unwrap();
    match reply.recv() {
        Some(Event::Data(body)) => {
            let data = reply.decode(&body).unwrap();
            assert_eq!(reply.recv(), Some(Event::End(Status::Ok)));
            Ok(data)
        }
        Some(Event::End(status)) => Err(status),
        None => panic!("no answer to {op:?}"),
    }
}

/// `op`'s exit status.
fn status(client: &Mux, op: &ProcessOp) -> ExitStatus {
    match ask(client, op) {
        Ok(ProcessData::Status(status)) => ExitStatus::from_raw(status.0),
        other => panic!("{op:?} got {other:?}"),
    }
}

fn not_found(answer: Result<ProcessData, Status>) -> bool {
    matches!(
        answer,
        Err(Status::Error(IoError {
            kind: IoKind::NotFound,
            ..
        }))
    )
}

fn alive(pid: u32) -> bool {
    // SAFETY: kill has no memory preconditions; signal 0 only checks.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[test]
fn a_program_runs_on_a_dynamic_channel_of_its_own() {
    let _hung = watchdog();
    let client = session();
    let one = open(&client, sh("exit 0", OUT)).unwrap();
    let two = open(&client, sh("exit 0", OUT)).unwrap();
    assert!(one.stream.chan() >= chan::FIRST_DYNAMIC);
    assert!(two.stream.chan() >= chan::FIRST_DYNAMIC);
    assert_ne!(one.stream.chan(), two.stream.chan());
    assert_ne!(one.started.id, two.started.id);
    assert!(one.started.pid > 0 && one.started.stderr.is_none());
}

#[test]
fn stdout_is_raw_data_ended_at_its_end() {
    let _hung = watchdog();
    let client = session();
    let mut program = open(&client, sh("printf 'one\\ntwo\\n'", OUT)).unwrap();
    assert_eq!(
        read_to_end(&mut program.stream),
        (b"one\ntwo\n".to_vec(), Status::Ok)
    );
}

#[test]
fn stdin_is_raw_data_and_ending_it_closes_stdin() {
    let _hung = watchdog();
    let client = session();
    let stdio = ProcStdio { stdin: true, ..OUT };
    let mut program = open(&client, sh("cat; echo done", stdio)).unwrap();
    program.stream.send_bytes(b"typed\n").unwrap();
    assert_eq!(read_line(&mut program.stream), "typed\n");
    // `cat` reads the end, and the script goes on.
    program.stream.end(Status::Ok).unwrap();
    assert_eq!(
        read_to_end(&mut program.stream),
        (b"done\n".to_vec(), Status::Ok)
    );
}

#[test]
fn stderr_piped_apart_is_raw_data_on_a_channel_of_its_own() {
    let _hung = watchdog();
    let client = session();
    let stdio = ProcStdio {
        stderr: ProcStderr::Piped,
        ..OUT
    };
    let mut program = open(&client, sh("echo out; echo err >&2", stdio)).unwrap();
    let errors = program.started.stderr.expect("a stderr channel");
    assert!(errors >= chan::FIRST_DYNAMIC && errors != program.stream.chan());
    let mut stderr = client.stream(errors).unwrap();
    stderr.end(Status::Ok).unwrap();
    assert_eq!(read_to_end(&mut stderr), (b"err\n".to_vec(), Status::Ok));
    assert_eq!(
        read_to_end(&mut program.stream),
        (b"out\n".to_vec(), Status::Ok)
    );
}

#[test]
fn stderr_to_stdout_comes_on_stdouts_channel_in_order() {
    let _hung = watchdog();
    let client = session();
    let stdio = ProcStdio {
        stderr: ProcStderr::Stdout,
        ..OUT
    };
    let mut program = open(&client, sh("echo 1; echo 2 >&2; echo 3", stdio)).unwrap();
    assert!(program.started.stderr.is_none());
    assert_eq!(
        read_to_end(&mut program.stream),
        (b"1\n2\n3\n".to_vec(), Status::Ok)
    );
}

#[test]
fn channel_5_answers_the_exit_status() {
    let _hung = watchdog();
    let client = session();
    let program = open(&client, sh("exit 3", OUT)).unwrap();
    let id = program.started.id;
    assert_eq!(status(&client, &ProcessOp::Exited(id)).code(), Some(3));
    assert_eq!(status(&client, &ProcessOp::Wait(id)).code(), Some(3));
}

#[test]
fn exited_leaves_what_the_program_started_running() {
    let _hung = watchdog();
    let client = session();
    // The background `sleep` keeps stdout open past the shell's exit.
    let mut program = open(&client, sh("sleep 1000 & echo $!", OUT)).unwrap();
    let left: u32 = read_line(&mut program.stream).trim().parse().unwrap();
    let id = program.started.id;
    assert_eq!(status(&client, &ProcessOp::Exited(id)).code(), Some(0));
    assert!(alive(left));
    // The wait kills it: the group's last holder of stdout goes.
    assert_eq!(status(&client, &ProcessOp::Wait(id)).code(), Some(0));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn kill_ends_the_whole_group_at_once() {
    let _hung = watchdog();
    let client = session();
    let mut program = open(&client, sh("sleep 1000 & echo ready; wait", OUT)).unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    let killed = status(&client, &ProcessOp::Kill(program.started.id));
    assert_eq!(killed.signal(), Some(libc::SIGKILL));
    // The background `sleep` held stdout: it's gone too.
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn cancel_sends_term_to_the_group_first() {
    let _hung = watchdog();
    let client = session();
    let mut program = open(&client, sh("sleep 1000 & echo ready; wait", OUT)).unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    // A grace far past the test's limit: only the TERM can end it in time.
    let cancel = ProcessOp::Cancel {
        id: program.started.id,
        grace_ms: 600_000,
    };
    assert_eq!(status(&client, &cancel).signal(), Some(libc::SIGTERM));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn cancel_kills_the_group_once_its_grace_is_over() {
    let _hung = watchdog();
    let client = session();
    let script = "trap '' TERM; sleep 1000 & echo ready; wait";
    let mut program = open(&client, sh(script, OUT)).unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    let cancel = ProcessOp::Cancel {
        id: program.started.id,
        grace_ms: 50,
    };
    assert_eq!(status(&client, &cancel).signal(), Some(libc::SIGKILL));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn a_cancel_sends_term_once_while_the_group_ends() {
    let _hung = watchdog();
    let client = session();
    // The shell goes at the TERM; what it started says each TERM it gets.
    let script = r#"perl -e '$| = 1; $SIG{TERM} = sub { print qq(term\n) }; print qq(ready\n); sleep 1 while 1' & wait"#;
    let mut program = open(&client, sh(script, OUT)).unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    let id = program.started.id;
    let cancel = ProcessOp::Cancel {
        id,
        grace_ms: 600_000,
    };
    let mut cancelled = client.request(chan::PROCESS, &cancel).unwrap();
    assert_eq!(read_line(&mut program.stream), "term\n");
    assert_eq!(
        status(&client, &ProcessOp::Exited(id)).signal(),
        Some(libc::SIGTERM)
    );
    // The shell has gone, and the rest of the group still has its grace:
    // no second TERM comes before the kill that ends it.
    let killed = status(&client, &ProcessOp::Kill(id));
    assert_eq!(killed.signal(), Some(libc::SIGTERM));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
    let Some(Event::Data(body)) = cancelled.recv() else {
        panic!("the cancel got no status");
    };
    let ProcessData::Status(status) = cancelled.decode(&body).unwrap() else {
        panic!("the cancel got {body:?}");
    };
    assert_eq!(ExitStatus::from_raw(status.0).signal(), Some(libc::SIGTERM));
}

/// Leaves its process group for one its child leads, and says so. The
/// child goes once it has.
const LEAVES_ITS_GROUP: &str = r#"
$| = 1;
pipe(my $r, my $w) or die "pipe: $!";
my $kid = fork() // die "fork: $!";
if (!$kid) { close $w; setpgrp(0, 0); <$r>; exit 0 }
close $r;
setpgrp($kid, $kid);
setpgrp(0, $kid) or die "setpgrp: $!";
print "left\n";
sleep 1000;
"#;

/// A program that has left its group: its group's signals miss it.
fn one_that_left_its_group(client: &Mux) -> Program {
    let leaves = ProcOpen {
        program: "perl".into(),
        args: vec!["-e".into(), LEAVES_ITS_GROUP.into()],
        ..sh("", OUT)
    };
    let mut program = open(client, leaves).unwrap();
    assert_eq!(read_line(&mut program.stream), "left\n");
    let pid = program.started.pid as libc::pid_t;
    // SAFETY: getpgid takes no pointers.
    assert_ne!(unsafe { libc::getpgid(pid) }, pid);
    program
}

#[test]
fn kill_reaches_a_program_that_left_its_group() {
    let _hung = watchdog();
    let client = session();
    let mut program = one_that_left_its_group(&client);
    let killed = status(&client, &ProcessOp::Kill(program.started.id));
    assert_eq!(killed.signal(), Some(libc::SIGKILL));
    // Its child held stdout, and went with it.
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn a_cancels_grace_ends_a_program_that_left_its_group() {
    let _hung = watchdog();
    let client = session();
    let program = one_that_left_its_group(&client);
    let cancel = ProcessOp::Cancel {
        id: program.started.id,
        grace_ms: 50,
    };
    assert_eq!(status(&client, &cancel).signal(), Some(libc::SIGKILL));
    assert!(!alive(program.started.pid));
}

/// [`LEAVES_ITS_GROUP`], with a child left behind in the group it leaves,
/// which says each TERM it gets: the program says `left` once that child
/// listens. Both children go once the program has.
const LEAVES_ONE_BEHIND: &str = r#"
$| = 1;
pipe(my $r, my $w) or die "pipe: $!";
pipe(my $listening, my $listens) or die "pipe: $!";
my $behind = fork() // die "fork: $!";
if (!$behind) {
    close $w; close $listening;
    $SIG{TERM} = sub { print "term\n" };
    close $listens;
    1 while !defined(sysread($r, my $byte, 1)) && $!{EINTR};
    exit 0;
}
close $listens;
1 while !defined(sysread($listening, my $byte, 1)) && $!{EINTR};
my $kid = fork() // die "fork: $!";
if (!$kid) { close $w; setpgrp(0, 0); <$r>; exit 0 }
close $r;
setpgrp($kid, $kid);
setpgrp(0, $kid) or die "setpgrp: $!";
print "left\n";
sleep 1000;
"#;

/// A program that has left its group, cancelled with a grace past the
/// test's limit: the cancel's answer, once the group has had its TERM.
fn cancelling_one_that_left_its_group(client: &Mux) -> (Program, Stream) {
    let leaves = ProcOpen {
        program: "perl".into(),
        args: vec!["-e".into(), LEAVES_ONE_BEHIND.into()],
        ..sh("", OUT)
    };
    let mut program = open(client, leaves).unwrap();
    assert_eq!(read_line(&mut program.stream), "left\n");
    let pid = program.started.pid as libc::pid_t;
    // SAFETY: getpgid takes no pointers.
    assert_ne!(unsafe { libc::getpgid(pid) }, pid);
    let cancel = ProcessOp::Cancel {
        id: program.started.id,
        grace_ms: 600_000,
    };
    let cancelled = client.request(chan::PROCESS, &cancel).unwrap();
    // The cancel is under way: what it ends now, it ends mid-grace.
    assert_eq!(read_line(&mut program.stream), "term\n");
    (program, cancelled)
}

/// The status `reply` answers with.
fn answered(mut reply: Stream) -> ExitStatus {
    let Some(Event::Data(body)) = reply.recv() else {
        panic!("no status");
    };
    let ProcessData::Status(status) = reply.decode(&body).unwrap() else {
        panic!("{body:?} for a status");
    };
    ExitStatus::from_raw(status.0)
}

#[test]
fn a_kill_during_a_cancel_reaches_a_program_that_left_its_group() {
    let _hung = watchdog();
    let client = session();
    let (mut program, cancelled) = cancelling_one_that_left_its_group(&client);
    let killed = status(&client, &ProcessOp::Kill(program.started.id));
    assert_eq!(killed.signal(), Some(libc::SIGKILL));
    assert_eq!(answered(cancelled).signal(), Some(libc::SIGKILL));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn a_nearer_cancel_during_a_cancel_reaches_a_program_that_left_its_group() {
    let _hung = watchdog();
    let client = session();
    let (mut program, cancelled) = cancelling_one_that_left_its_group(&client);
    let nearer = ProcessOp::Cancel {
        id: program.started.id,
        grace_ms: 50,
    };
    assert_eq!(status(&client, &nearer).signal(), Some(libc::SIGKILL));
    assert_eq!(answered(cancelled).signal(), Some(libc::SIGKILL));
    assert_eq!(read_to_end(&mut program.stream), (Vec::new(), Status::Ok));
}

#[test]
fn a_teardown_during_a_cancel_ends_a_program_that_left_its_group() {
    let _hung = watchdog();
    let (_host, running, client, token) = on_a_daemon(Config {
        grace: GRACE,
        ..Config::default()
    });
    let (daemon, clock) = (&running.daemon, &running.clock);
    let (program, _cancelled) = cancelling_one_that_left_its_group(&client);
    let pid = program.started.pid;
    client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));

    clock.advance(GRACE);
    assert!(daemon.settle());
    clock.advance(TERM_WAIT);
    assert!(daemon.wait_for(|s| s.torn_down.iter().any(|t| t.session == token)));
    let ended = daemon.snapshot();
    let [torn_down] = &ended.torn_down[..] else {
        panic!("{ended:?}");
    };
    assert_eq!(
        (torn_down.exits.iter())
            .map(|(reaped, status)| (*reaped, status.signal()))
            .collect::<Vec<_>>(),
        [(pid, Some(libc::SIGKILL))]
    );
    assert!(!alive(pid));
}

#[test]
fn a_signal_reaches_the_group_until_the_program_is_reaped() {
    let _hung = watchdog();
    let client = session();
    let mut program = open(&client, sh("sleep 1000 & echo ready; wait", OUT)).unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    let id = program.started.id;
    let terminate = ProcessOp::Signal(id, ProcSignal::Terminate);
    assert_eq!(ask(&client, &terminate), Ok(ProcessData::Signalled(true)));
    assert_eq!(
        status(&client, &ProcessOp::Exited(id)).signal(),
        Some(libc::SIGTERM)
    );
    status(&client, &ProcessOp::Wait(id));
    // Reaped and forgotten: nothing is sent, and its id names nothing.
    let kill = ProcessOp::Signal(id, ProcSignal::Kill);
    assert_eq!(ask(&client, &kill), Ok(ProcessData::Signalled(false)));
    assert!(not_found(ask(&client, &ProcessOp::Exited(id))));
    assert!(not_found(ask(&client, &ProcessOp::Wait(id))));
}

#[test]
fn cancelling_stdout_closes_the_programs_pipe() {
    let _hung = watchdog();
    let client = session();
    let mut program = open(&client, sh("exec yes", OUT)).unwrap();
    assert!(read_line(&mut program.stream).starts_with("y\n"));
    // The client let go of stdout: `yes` writes to a closed pipe.
    program.stream.cancel();
    let wait = ProcessOp::Wait(program.started.id);
    assert_eq!(status(&client, &wait).signal(), Some(libc::SIGPIPE));
}

#[test]
fn cancelling_idle_stdout_closes_the_programs_pipe_before_its_next_write() {
    let _hung = watchdog();
    let client = session();
    let stdio = ProcStdio { stdin: true, ..OUT };
    let mut program = open(
        &client,
        sh("echo ready; read go; while :; do echo after; done", stdio),
    )
    .unwrap();
    assert_eq!(read_line(&mut program.stream), "ready\n");
    // It writes nothing until it reads its stdin: the cancel ends the
    // host's direction meanwhile.
    program.stream.cancel();
    assert_eq!(read_to_end(&mut program.stream).1, Status::Cancelled);
    // Its writes fail from here on. (Not its first, at once: another
    // test's spawn may hold a copy of the pipe from its fork to its exec.)
    program.stream.send_bytes(b"go\n").unwrap();
    let wait = ProcessOp::Wait(program.started.id);
    assert_eq!(status(&client, &wait).signal(), Some(libc::SIGPIPE));
}

#[test]
fn cancelling_idle_stderr_closes_the_programs_pipe_before_its_next_write() {
    let _hung = watchdog();
    let client = session();
    let stdio = ProcStdio {
        stdin: true,
        stdout: false,
        stderr: ProcStderr::Piped,
    };
    let script = "echo ready >&2; read go; while :; do echo after >&2; done";
    let program = open(&client, sh(script, stdio)).unwrap();
    let mut stderr = client.stream(program.started.stderr.unwrap()).unwrap();
    stderr.end(Status::Ok).unwrap();
    assert_eq!(read_line(&mut stderr), "ready\n");
    stderr.cancel();
    assert_eq!(read_to_end(&mut stderr).1, Status::Cancelled);
    // As stdout's, above.
    program.stream.send_bytes(b"go\n").unwrap();
    let wait = ProcessOp::Wait(program.started.id);
    assert_eq!(status(&client, &wait).signal(), Some(libc::SIGPIPE));
}

#[test]
fn a_program_that_cannot_start_fails_the_open() {
    let _hung = watchdog();
    let client = session();
    let missing = ProcOpen {
        program: "/nonexistent/tenmoku-test-program".into(),
        ..sh("", OUT)
    };
    let err = open(&client, missing).err().unwrap();
    assert_eq!(err.kind, IoKind::NotFound);
    let relative = ProcOpen {
        cwd: "relative/dir".into(),
        ..sh("exit 0", OUT)
    };
    let err = open(&client, relative).err().unwrap();
    assert_eq!(err.kind, IoKind::InvalidInput);
}

#[test]
fn control_of_a_program_the_session_never_ran_is_not_found() {
    let _hung = watchdog();
    let client = session();
    assert!(not_found(ask(&client, &ProcessOp::Wait(ProcId(999)))));
    let kill = ProcessOp::Signal(ProcId(999), ProcSignal::Kill);
    assert_eq!(ask(&client, &kill), Ok(ProcessData::Signalled(false)));
}

/// A login shell that has `PATH` set to `path`, whatever its profile
/// says: it takes `-l` and runs the rest under `/bin/sh`.
fn login_shell(dir: &Path, path: &str) -> std::path::PathBuf {
    let shell = dir.join("login-shell");
    let script = format!("#!/bin/sh\nshift\nPATH='{path}'\nexport PATH\nexec /bin/sh \"$@\"\n");
    std::fs::write(&shell, script).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    shell
}

/// A session whose host looks programs up on `login`'s `PATH`, and a
/// folder on that `PATH` holding the program `tenmoku-probe`.
fn session_on_a_login_path() -> (tempfile::TempDir, Mux, String) {
    let dir = tempfile::tempdir().unwrap();
    let dir_path = std::fs::canonicalize(dir.path()).unwrap();
    let bin = dir_path.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let probe = bin.join("tenmoku-probe");
    std::fs::write(&probe, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let shell = login_shell(&dir_path, &path);
    // The shell runs at once, so one starved past fe-lsp's 2 s limit (which
    // isn't what is tested) is tried again, with no deadline of this test's
    // own: the runner's timeout stops one that can never give its PATH.
    let login = loop {
        let login = Arc::new(fe_lsp::LoginPath::new(&shell));
        if login.path().is_some() {
            break login;
        }
    };
    let hosts = Hosts {
        process: Arc::new(LocalProcess::with_login_shell(Arc::new(
            HostShell::from_login(login),
        ))),
        ..Hosts::local()
    };
    (dir, session_with(hosts), path)
}

#[test]
fn login_path_is_the_login_shells() {
    let _hung = watchdog();
    let (_dir, client, path) = session_on_a_login_path();
    assert_eq!(
        ask(&client, &ProcessOp::LoginPath),
        Ok(ProcessData::Path(Some(PathBytes::from(path.as_str()))))
    );
}

#[test]
fn which_finds_a_bare_name_on_the_login_shells_path() {
    let _hung = watchdog();
    let (dir, client, _) = session_on_a_login_path();
    let probe = std::fs::canonicalize(dir.path())
        .unwrap()
        .join("bin/tenmoku-probe");
    assert_eq!(
        ask(&client, &ProcessOp::Which("tenmoku-probe".into())),
        Ok(ProcessData::Path(Some(PathBytes::from(probe.as_path()))))
    );
}

#[test]
fn which_finds_nothing_for_a_name_off_the_login_shells_path() {
    let _hung = watchdog();
    let (_dir, client, _) = session_on_a_login_path();
    assert_eq!(
        ask(&client, &ProcessOp::Which("tenmoku-not-a-program".into())),
        Ok(ProcessData::Path(None))
    );
}

/// A daemon on a manual clock with a minute's grace, a client's session
/// on it, and two programs there: one TERM ends, one that ignores TERM.
/// Each has a background `sleep` in its group.
struct Torn {
    _host: Host,
    running: common::Running,
    client: Mux,
    token: fe_remote_proto::SessionToken,
    quits: Program,
    stays: Program,
}

const GRACE: Duration = Duration::from_secs(60);

/// A daemon on a manual clock run with `config`, and a client's session
/// on it.
fn on_a_daemon(config: Config) -> (Host, common::Running, Mux, fe_remote_proto::SessionToken) {
    let host = Host::new();
    let running = run_daemon(&host, config);
    let (client, welcome) =
        handshake(common::socket_link(&host.paths()), client_config(), None).unwrap();
    (host, running, client, welcome.session)
}

fn two_programs_in_a_session() -> Torn {
    let (host, running, client, token) = on_a_daemon(Config {
        grace: GRACE,
        ..Config::default()
    });
    let mut quits = open(&client, sh("sleep 1000 & echo ready; wait", OUT)).unwrap();
    assert_eq!(read_line(&mut quits.stream), "ready\n");
    let script = "trap '' TERM; sleep 1000 & echo ready; wait";
    let mut stays = open(&client, sh(script, OUT)).unwrap();
    assert_eq!(read_line(&mut stays.stream), "ready\n");
    Torn {
        _host: host,
        running,
        client,
        token,
        quits,
        stays,
    }
}

#[test]
fn a_sessions_programs_are_among_its_groups() {
    let _hung = watchdog();
    let torn = two_programs_in_a_session();
    let snapshot = torn.running.daemon.snapshot();
    let groups = &snapshot.session(torn.token).unwrap().groups;
    assert!(groups.contains(&torn.quits.started.pid), "{groups:?}");
    assert!(groups.contains(&torn.stays.started.pid), "{groups:?}");
}

#[test]
fn a_program_outlives_its_link_and_a_resumed_session_reaches_it() {
    let _hung = watchdog();
    let torn = two_programs_in_a_session();
    let daemon = &torn.running.daemon;
    let token = torn.token;
    let pid = torn.quits.started.pid;
    drop(torn.quits.stream);
    torn.client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));
    assert!(alive(pid));

    let resume = Resume {
        session: token,
        streams: Vec::new(),
    };
    let (client, welcome, _served) = common::serve_client(daemon, Some(resume));
    assert_eq!(welcome.session, token);
    let id = torn.quits.started.id;
    let terminate = ProcessOp::Signal(id, ProcSignal::Terminate);
    assert_eq!(ask(&client, &terminate), Ok(ProcessData::Signalled(true)));
    assert_eq!(
        status(&client, &ProcessOp::Wait(id)).signal(),
        Some(libc::SIGTERM)
    );
}

#[test]
fn a_sessions_teardown_ends_its_programs_term_then_kill() {
    let _hung = watchdog();
    let torn = two_programs_in_a_session();
    let daemon = &torn.running.daemon;
    let clock = &torn.running.clock;
    let token = torn.token;
    let (quits, stays) = (torn.quits.started.pid, torn.stays.started.pid);
    torn.client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));

    clock.advance(GRACE);
    assert!(daemon.settle());
    assert_eq!(daemon.snapshot().ending, [token]);
    // Between the TERM and the KILL, what ignores TERM still runs.
    assert!(alive(stays));

    clock.advance(TERM_WAIT);
    assert!(
        daemon.wait_for(|s| s.ending.is_empty() && s.reaping.is_empty() && !s.torn_down.is_empty())
    );
    let ended = daemon.snapshot();
    let [torn_down] = &ended.torn_down[..] else {
        panic!("{ended:?}");
    };
    assert_eq!(torn_down.session, token);
    let signal = |pid: u32| {
        let (_, status) = torn_down.exits.iter().find(|(p, _)| *p == pid).unwrap();
        status.signal()
    };
    assert_eq!(signal(quits), Some(libc::SIGTERM));
    assert_eq!(signal(stays), Some(libc::SIGKILL));
    assert!(!alive(stays));
}

#[test]
fn a_sessions_teardown_ends_a_program_that_left_its_group() {
    let _hung = watchdog();
    let (_host, running, client, token) = on_a_daemon(Config {
        grace: GRACE,
        ..Config::default()
    });
    let (daemon, clock) = (&running.daemon, &running.clock);
    let pid = one_that_left_its_group(&client).started.pid;
    client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));

    clock.advance(GRACE);
    assert!(daemon.settle());
    clock.advance(TERM_WAIT);
    assert!(daemon.wait_for(|s| s.torn_down.iter().any(|t| t.session == token)));
    let ended = daemon.snapshot();
    let [torn_down] = &ended.torn_down[..] else {
        panic!("{ended:?}");
    };
    let [(reaped, status)] = torn_down.exits[..] else {
        panic!("{ended:?}");
    };
    assert_eq!((reaped, status.signal()), (pid, Some(libc::SIGKILL)));
    assert!(!alive(pid));
}

/// A host whose spawns of a program with `HELD` in its environment wait
/// for the test to let them go, saying when one begins to.
struct Held {
    local: LocalProcess,
    begun: Mutex<mpsc::Sender<()>>,
    gate: Mutex<mpsc::Receiver<()>>,
}

impl ProcessHost for Held {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        if spec.env.iter().any(|(name, _)| name == "HELD") {
            let _ = self.begun.lock().unwrap().send(());
            let _ = self.gate.lock().unwrap().recv();
        }
        self.local.spawn(spec)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        self.local.which(program)
    }

    fn login_path(&self) -> Option<OsString> {
        self.local.login_path()
    }
}

/// A daemon on a manual clock with a minute's grace whose host holds
/// spawns ([`Held`]), and a client's session on it: the spawns' `begun`,
/// and their gate.
fn holding() -> (
    Host,
    common::Running,
    Mux,
    fe_remote_proto::SessionToken,
    mpsc::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (begun_tx, begun) = mpsc::channel();
    let (gate, gate_rx) = mpsc::channel();
    let hosts = Hosts {
        process: Arc::new(Held {
            local: LocalProcess::default(),
            begun: Mutex::new(begun_tx),
            gate: Mutex::new(gate_rx),
        }),
        ..Hosts::local()
    };
    let (host, running, client, token) = on_a_daemon(Config {
        grace: GRACE,
        hosts: Arc::new(move || hosts.clone()),
        ..Config::default()
    });
    (host, running, client, token, begun, gate)
}

/// Opens `exec sleep 1000` through [`Held`], which holds its start: the
/// open's reply.
fn open_held(client: &Mux) -> Stream {
    let stalls = ProcOpen {
        env: vec![("HELD".into(), "1".into())],
        ..sh("exec sleep 1000", OUT)
    };
    let open_stalls = ControlOp::Open(OpenTarget::Process(stalls));
    client.request(chan::CONTROL, &open_stalls).unwrap()
}

#[test]
fn a_stalled_start_holds_up_neither_its_session_nor_another() {
    let _hung = watchdog();
    let (host, running, client, token, begun, gate) = holding();
    let (daemon, clock) = (&running.daemon, &running.clock);
    let _opening = open_held(&client);
    begun.recv().unwrap();

    // The session's process control answers meanwhile.
    let kill = ProcessOp::Signal(ProcId(999), ProcSignal::Kill);
    assert_eq!(ask(&client, &kill), Ok(ProcessData::Signalled(false)));
    // Its teardown begins without waiting for the start.
    client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));
    clock.advance(GRACE);
    assert!(daemon.settle());
    assert_eq!(daemon.snapshot().ending, [token]);
    // Another session is served.
    let (other, _) = handshake(common::socket_link(&host.paths()), client_config(), None).unwrap();
    let mut served = open(&other, sh("echo served", OUT)).unwrap();
    assert_eq!(read_line(&mut served.stream), "served\n");

    // The start finishes once its session has ended: the program goes
    // with the session.
    gate.send(()).unwrap();
    clock.advance(TERM_WAIT);
    assert!(daemon.wait_for(|s| s.torn_down.iter().any(|t| t.session == token)));
    let ended = daemon.snapshot();
    let [torn_down] = &ended.torn_down[..] else {
        panic!("{ended:?}");
    };
    let [(pid, status)] = torn_down.exits[..] else {
        panic!("{ended:?}");
    };
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    assert!(!alive(pid));
}

#[test]
fn a_teardown_whose_reaper_thread_cant_start_still_ends_and_reaps_its_programs() {
    let _hung = watchdog();
    let (_host, running, client, token, begun, gate) = holding();
    let (daemon, clock) = (&running.daemon, &running.clock);
    let script = "trap '' TERM; echo ready; exec sleep 1000";
    let mut runs = open(&client, sh(script, OUT)).unwrap();
    assert_eq!(read_line(&mut runs.stream), "ready\n");
    let runs = runs.started.pid;
    let _opening = open_held(&client);
    begun.recv().unwrap();
    client.close();
    assert!(daemon.wait_for(|s| s.session(token).is_some_and(|s| !s.attached)));

    // The KILL goes, but no thread can wait for the session's teardown.
    tenmoku_server::testing::fail_reaper_thread_of(token);
    clock.advance(GRACE);
    assert!(daemon.settle());
    clock.advance(TERM_WAIT);
    assert!(daemon.settle());
    // The start still under way holds up the teardown's account.
    let held = daemon.snapshot();
    assert_eq!(held.reaping, [token], "{held:?}");

    // Once it's done, what it started goes with the rest, and the program
    // that was running is reaped as well.
    gate.send(()).unwrap();
    assert!(daemon.wait_for(|s| s.torn_down.iter().any(|t| t.session == token)));
    let ended = daemon.snapshot();
    assert!(ended.reaping.is_empty(), "{ended:?}");
    let [torn_down] = &ended.torn_down[..] else {
        panic!("{ended:?}");
    };
    let [(first, first_status), (second, second_status)] = torn_down.exits[..] else {
        panic!("{ended:?}");
    };
    assert!(first == runs || second == runs, "{ended:?}");
    assert_eq!(first_status.signal(), Some(libc::SIGKILL));
    assert_eq!(second_status.signal(), Some(libc::SIGKILL));
    assert!(!alive(first) && !alive(second));
}
