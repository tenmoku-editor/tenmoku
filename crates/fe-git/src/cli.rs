//! The `git` executable, the one way anything here writes to a repository.
//!
//! gix doesn't apply clean filters or autocrlf when staging, so writes run
//! `git` itself, as VS Code does. Every call blocks until git exits; callers
//! run it off the UI thread.

use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::{GitError, Workdir};

/// What a call to git is for: reads leave the index alone, so they must not
/// take its optional locks and race a write running beside them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Read,
    Write,
}

/// Runs `git -C <workdir> <args>`, with `stdin` piped in when given, and
/// returns its stdout. A missing `git` is [`GitError::GitMissing`]; a non-zero
/// exit is [`GitError::Command`].
pub(crate) fn run(
    workdir: &Workdir,
    access: Access,
    args: &[OsString],
    stdin: Option<&[u8]>,
) -> Result<Vec<u8>, GitError> {
    let output = run_raw(workdir, access, args, stdin, &[])?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    Err(GitError::Command {
        args: args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

/// Like [`run`], with extra environment variables, and the whole [`Output`]
/// returned whatever the exit status.
pub(crate) fn run_raw(
    workdir: &Workdir,
    access: Access,
    args: &[OsString],
    stdin: Option<&[u8]>,
    envs: &[(&str, &Path)],
) -> Result<Output, GitError> {
    run_raw_with(workdir, access, args, stdin, envs, Start::Here)
}

/// Where [`run_raw_with`] starts git. Unix only: elsewhere it's always
/// [`Start::Here`], and a group is never told.
#[derive(Clone, Copy)]
pub(crate) enum Start<'a> {
    /// In the app's process group and session.
    Here,
    /// In a process group of its own, whose id (git's pid) this is told once
    /// it's started, so all it runs can be stopped together.
    #[cfg_attr(not(unix), allow(dead_code))]
    Group(&'a dyn Fn(u32)),
    /// In a session of its own, with no controlling terminal: nothing it
    /// runs, ssh among them, can prompt on the one the app was started from.
    Session,
}

/// Like [`run_raw`], started as `start` says.
pub(crate) fn run_raw_with(
    workdir: &Workdir,
    access: Access,
    args: &[OsString],
    stdin: Option<&[u8]>,
    envs: &[(&str, &Path)],
    start: Start<'_>,
) -> Result<Output, GitError> {
    // Nothing runs once the repository's grant is revoked.
    workdir.check()?;
    let mut command = Command::new("git");
    // Paths are literal file names, never pathspec patterns. Not for
    // `stash`, which is never given paths: `push --include-untracked`
    // cleans with a `:/` pathspec of its own, which would then name no
    // file, leaving behind the untracked files it stashed.
    if args.first().is_none_or(|arg| arg != "stash") {
        command.arg("--literal-pathspecs");
    }
    command
        .arg("-C")
        .arg(&**workdir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.envs(envs.iter().copied());
    // No console window for git from a GUI app (`CREATE_NO_WINDOW`).
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    if access == Access::Read {
        command.env("GIT_OPTIONAL_LOCKS", "0");
    }
    #[cfg(unix)]
    match start {
        Start::Here => {}
        Start::Group(_) => {
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
        }
        Start::Session => {
            // SAFETY: setsid is async-signal-safe, and the closure touches
            // nothing else between fork and exec.
            unsafe {
                std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                    rustix::process::setsid().map(drop).map_err(Into::into)
                });
            }
        }
    }
    let mut child = command.spawn().map_err(|err| match err.kind() {
        ErrorKind::NotFound => GitError::GitMissing,
        _ => GitError::Io(err.to_string()),
    })?;
    #[cfg(unix)]
    if let Start::Group(group) = start {
        group(child.id());
    }
    #[cfg(not(unix))]
    let _ = start;
    // Written on its own thread: git may not read stdin until a hook has run,
    // and the hook's output must be drained meanwhile.
    let writer = match (stdin, child.stdin.take()) {
        (Some(input), Some(mut pipe)) => {
            let input = input.to_vec();
            Some(std::thread::spawn(move || pipe.write_all(&input)))
        }
        _ => None,
    };
    let output = child
        .wait_with_output()
        .map_err(|err| GitError::Io(err.to_string()))?;
    if let Some(writer) = writer {
        // A git that exits early closes the pipe; its status says why.
        match writer.join() {
            Ok(Err(err)) if err.kind() != ErrorKind::BrokenPipe => {
                return Err(GitError::Io(err.to_string()));
            }
            _ => {}
        }
    }
    Ok(output)
}
