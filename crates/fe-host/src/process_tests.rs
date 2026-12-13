//! [`LocalProcess`]: programs as kiln-core's `ProcessTree`s, through `sh`.

use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Read, Write},
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use super::{ErrPipe, LocalProcess, LoginShell, Pipe, ProcSpec, ProcStdio, ProcessHost, ProcessIo};

/// `sh -c script` in the temporary folder, its streams as `stdio` says.
fn sh(script: &str, stdio: ProcStdio) -> ProcSpec {
    ProcSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: Vec::new(),
        cwd: std::env::temp_dir(),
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

fn start(spec: ProcSpec) -> ProcessIo {
    LocalProcess::default().spawn(spec).unwrap()
}

/// The next line of `io`'s stdout.
fn line(stdout: &mut BufReader<Box<dyn Read + Send>>) -> String {
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    line.trim_end().to_owned()
}

#[test]
fn output_has_both_streams_and_the_status() {
    let io = start(sh("echo out; echo err >&2; exit 3", piped(ErrPipe::Piped)));
    let output = io.output().unwrap();
    assert_eq!(output.stdout, b"out\n");
    assert_eq!(output.stderr, b"err\n");
    assert_eq!(output.status.code(), Some(3));
}

#[test]
fn stderr_to_stdout_reads_in_the_order_written() {
    let io = start(sh("echo 1; echo 2 >&2; echo 3", piped(ErrPipe::Stdout)));
    assert!(io.stderr.is_none());
    let output = io.output().unwrap();
    assert_eq!(output.stdout, b"1\n2\n3\n");
}

#[test]
fn a_local_program_has_no_link_to_watch() {
    let io = start(sh("exit 0", piped(ErrPipe::Piped)));
    assert!(io.stdout_link.is_none() && io.stderr_link.is_none());
    io.output().unwrap();
}

#[test]
fn a_null_stream_is_handed_back_as_none() {
    let io = start(sh("exit 0", ProcStdio::default()));
    assert!(io.stdin.is_none() && io.stdout.is_none() && io.stderr.is_none());
    assert!(io.output().unwrap().status.success());
}

/// What the pipe `fd` holds to its end, read through a copy of it.
fn read_through(fd: Option<std::os::fd::RawFd>) -> String {
    // SAFETY: the reader holding `fd` open is held by the caller.
    let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd.unwrap()) };
    let mut pipe = std::fs::File::from(fd.try_clone_to_owned().unwrap());
    let mut text = String::new();
    pipe.read_to_string(&mut text).unwrap();
    text
}

#[test]
fn the_fds_are_the_pipes_stdout_and_stderr_read() {
    let io = start(sh("echo out; echo err >&2", piped(ErrPipe::Piped)));
    assert_eq!(read_through(io.stdout_fd), "out\n");
    assert_eq!(read_through(io.stderr_fd), "err\n");
    assert!(io.output().unwrap().status.success());
}

#[test]
fn a_stream_with_no_pipe_of_its_own_has_no_fd() {
    let io = start(sh("exit 0", ProcStdio::default()));
    assert_eq!((io.stdout_fd, io.stderr_fd), (None, None));
    let merged = start(sh("echo 1; echo 2 >&2", piped(ErrPipe::Stdout)));
    assert_eq!(merged.stderr_fd, None);
    assert_eq!(read_through(merged.stdout_fd), "1\n2\n");
}

#[test]
fn stdin_is_written_through() {
    let stdio = ProcStdio {
        stdin: Pipe::Piped,
        ..piped(ErrPipe::Null)
    };
    let mut io = start(sh("cat", stdio));
    io.stdin.as_mut().unwrap().write_all(b"hello\n").unwrap();
    assert_eq!(io.output().unwrap().stdout, b"hello\n");
}

#[test]
fn env_and_cwd_are_the_programs() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dunce::canonicalize(dir.path()).unwrap();
    let spec = ProcSpec {
        env: vec![("FE_HOST_TEST".into(), "set".into())],
        cwd: cwd.clone(),
        ..sh("echo $FE_HOST_TEST; pwd -P", piped(ErrPipe::Null))
    };
    let output = start(spec).output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text, format!("set\n{}\n", cwd.display()));
}

#[test]
fn a_program_that_cant_start_is_an_error() {
    let spec = ProcSpec {
        program: "/nonexistent/fe-host-test".into(),
        ..sh("", ProcStdio::default())
    };
    assert!(LocalProcess::default().spawn(spec).is_err());
}

#[test]
fn interrupt_sends_sigint_to_the_tree() {
    let script = "trap 'echo interrupted; exit 7' INT; echo ready; while :; do sleep 0.01; done";
    let mut io = start(sh(script, piped(ErrPipe::Null)));
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    assert!(io.kill.interrupt());
    assert_eq!(line(&mut stdout), "interrupted");
    assert_eq!(io.exited.wait().unwrap().code(), Some(7));
}

#[test]
fn kill_ends_the_tree_and_nothing_is_signalled_once_reaped() {
    let mut io = start(sh("sleep 30 & wait", ProcStdio::default()));
    assert!(io.exited.try_wait().unwrap().is_none());
    assert!(io.kill.kill());
    let status = io.exited.kill().unwrap();
    // SIGKILL.
    assert_eq!(status.signal(), Some(9));
    assert!(!io.kill.terminate());
    assert!(!io.kill.kill());
    assert!(!io.kill.interrupt());
}

#[test]
fn cancel_within_asks_first() {
    let script = "trap 'exit 5' TERM; echo ready; while :; do sleep 0.01; done";
    let mut io = start(sh(script, piped(ErrPipe::Null)));
    let mut stdout = BufReader::new(io.stdout.take().unwrap());
    assert_eq!(line(&mut stdout), "ready");
    let status = io.exited.cancel_within(Duration::from_secs(60)).unwrap();
    assert_eq!(status.code(), Some(5));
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
fn the_login_path_is_the_login_shells() {
    let host = LocalProcess::with_login_shell(Arc::new(Login));
    assert_eq!(host.login_path(), Some("/login".into()));
    assert_eq!(LocalProcess::default().login_path(), None);
}

#[test]
fn which_looks_a_bare_name_up_and_takes_a_path_as_given() {
    let host = LocalProcess::with_login_shell(Arc::new(Login));
    assert_eq!(host.which("cargo".as_ref()), Some("/login/cargo".into()));
    assert_eq!(host.which("bin/cargo".as_ref()), Some("bin/cargo".into()));
    assert_eq!(host.which("/x/cargo".as_ref()), Some("/x/cargo".into()));
    assert_eq!(LocalProcess::default().which("cargo".as_ref()), None);
}

#[test]
fn on_login_path_sets_path_unless_the_spec_does() {
    let host = LocalProcess::with_login_shell(Arc::new(Login));
    let spec = sh("", ProcStdio::default()).on_login_path(&host);
    assert_eq!(spec.env, [("PATH".into(), "/login".into())]);
    let own = vec![(OsString::from("PATH"), OsString::from("/own"))];
    let spec = ProcSpec {
        env: own.clone(),
        ..sh("", ProcStdio::default())
    };
    assert_eq!(spec.on_login_path(&host).env, own);
    let none = sh("", ProcStdio::default()).on_login_path(&LocalProcess::default());
    assert!(none.env.is_empty());
}
