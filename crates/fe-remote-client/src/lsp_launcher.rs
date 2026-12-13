//! [`RemoteLauncher`]: fe-lsp's [`ServerLauncher`] for a remote window
//! (D § 5, "Launchers that already exist get remote impls"): a language
//! server runs on the host, started through the window's [`ProcessHost`],
//! and fe-lsp speaks to the program's channel as it would to a local
//! child's stdio. Paths stay the host's (D § 2.2): the root fe-lsp gives is
//! a host path, and so is every path in the messages, which go through
//! untouched.
//!
//! A bare command is looked up on the host's login-shell `PATH` (the
//! host's `which`), which the server also gets, unless the spec's `env`
//! sets one: then the host looks it up on that. A command with a
//! directory in it is under the root unless it's absolute, as
//! [`fe_lsp::LocalLauncher`] has it. Whether a command is there to launch
//! ([`ServerLauncher::finds`]) asks the same of the host. Those calls run
//! on threads of their own, so a stopped launch returns at once and a
//! lookup gives up after [`SERVER_FIND_WITHIN`], whatever the link does.
//!
//! The program's pipes are blocking reads and writes of its channel, which
//! fe-lsp's async streams take turns at on [`blocking`]'s threads. Its exit
//! is waited for on a thread of its own, as [`fe_lsp::LocalLauncher`]'s is.
//! Nothing here touches this machine's files.

use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use fe_host::{
    ErrPipe, FileKind, FsHost, Pipe, ProcSpec, ProcStdio, ProcessExit, ProcessHost, ProcessIo,
    ProcessKill,
};
use fe_lsp::{ExitInfo, LaunchCancel, ServerIo, ServerLauncher, ServerProcess, ServerSpec};
use futures::channel::oneshot;
use futures::future::Either;

/// How long [`ServerLauncher::finds`] waits for the host by default
/// before it takes the command as not found: a lost link's calls may
/// wait for the next connection.
pub const SERVER_FIND_WITHIN: Duration = Duration::from_secs(10);

/// Starts language servers on a host, through its [`ProcessHost`], and
/// looks their commands up there, through its `which` and, for a command
/// with a directory, its [`FsHost`].
///
/// Those calls go over the link, which may be lost or slow, so each runs
/// on a thread of its own: a launch returns as soon as its
/// [`LaunchCancel`] fires, and a program that starts after that is ended
/// at once; `finds` gives up after [`SERVER_FIND_WITHIN`].
#[derive(Clone)]
pub struct RemoteLauncher {
    process: Arc<dyn ProcessHost>,
    fs: Arc<dyn FsHost>,
    find_within: Duration,
}

impl RemoteLauncher {
    /// Servers run by `process`, their commands looked for on `fs`: a
    /// remote window's hosts.
    pub fn new(process: Arc<dyn ProcessHost>, fs: Arc<dyn FsHost>) -> Self {
        Self {
            process,
            fs,
            find_within: SERVER_FIND_WITHIN,
        }
    }

    /// This, with `finds` giving up after `within` rather than
    /// [`SERVER_FIND_WITHIN`].
    pub fn finding_within(self, within: Duration) -> Self {
        Self {
            find_within: within,
            ..self
        }
    }

    /// What runs for `spec` at `root`: `None` for a bare command the host
    /// doesn't find on its login `PATH`. With a `PATH` of the spec's own, a
    /// bare command goes as it is, for the host to look up on that.
    fn program(&self, spec: &ServerSpec, root: &Path) -> Option<PathBuf> {
        let command = &spec.command;
        if !is_bare(command) {
            return Some(root.join(command));
        }
        if spec_path(spec).is_some() {
            return Some(command.clone());
        }
        self.process.which(command.as_os_str())
    }

    /// Looks `spec`'s command up and starts it at `root`, blocking on the
    /// host, unless `cancel` fired meanwhile.
    fn start(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ProcessIo> {
        let program = self.program(spec, root).ok_or_else(|| {
            let why = kiln_l10n::tr!(
                "lsp-server-not-found",
                name = spec.command.display().to_string()
            );
            io::Error::new(io::ErrorKind::NotFound, why.to_string())
        })?;
        let proc = ProcSpec {
            program: program.into_os_string(),
            args: spec.args.iter().map(OsString::from).collect(),
            env: (spec.env.iter())
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect(),
            cwd: root.to_owned(),
            stdio: ProcStdio {
                stdin: Pipe::Piped,
                stdout: Pipe::Piped,
                stderr: ErrPipe::Piped,
            },
        }
        // Also for a command found already: a server may run other
        // programs off its PATH (`#!/usr/bin/env node`).
        .on_login_path(&*self.process);
        // The lookups took round trips: a launch stopped meanwhile (its
        // folder untrusted, say) starts nothing.
        if cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.process.spawn(proc)
    }

    /// Whether the host has the command, blocking on the host.
    fn found(&self, spec: &ServerSpec, root: &Path) -> bool {
        let command = &spec.command;
        if is_bare(command) {
            return match spec_path(spec) {
                None => self.process.which(command.as_os_str()).is_some(),
                Some(path) => self.found_on(command, path, root),
            };
        }
        let file = root.join(command);
        matches!(self.fs.stat(&file), Ok(Some(stat)) if stat.kind == FileKind::File)
    }

    /// Whether a shell on the host, with `path` as its `PATH`, finds
    /// `command`.
    fn found_on(&self, command: &Path, path: &str, root: &Path) -> bool {
        let shell = ProcSpec {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                r#"command -v -- "$1" >/dev/null"#.into(),
                "sh".into(),
                command.as_os_str().to_owned(),
            ],
            env: vec![("PATH".into(), path.into())],
            cwd: root.to_owned(),
            stdio: ProcStdio::default(),
        };
        (self.process.spawn(shell))
            .and_then(|mut io| io.exited.wait())
            .is_ok_and(|status| status.success())
    }
}

impl std::fmt::Debug for RemoteLauncher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteLauncher").finish_non_exhaustive()
    }
}

/// Runs `call` on a thread of its own: its answer, in a channel. What it
/// answers once nobody waits is dropped there, which ends a program
/// started too late.
fn off_thread<T: Send + 'static>(
    name: &str,
    call: impl FnOnce() -> T + Send + 'static,
) -> io::Result<oneshot::Receiver<T>> {
    let (sender, answer) = oneshot::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _ = sender.send(call());
        })?;
    Ok(answer)
}

impl ServerLauncher for RemoteLauncher {
    /// Looks the command up and starts it, as [`Self::start`] does, on a
    /// thread of its own, and returns as soon as `cancel` fires, the
    /// program, should it start after that, ended at once.
    fn launch(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        let interrupted = || io::Error::from(io::ErrorKind::Interrupted);
        if cancel.is_cancelled() {
            return Err(interrupted());
        }
        let (this, spec_, root_) = (self.clone(), spec.clone(), root.to_owned());
        let cancel_ = cancel.clone();
        let started = off_thread("fe-lsp remote server launch", move || {
            this.start(&spec_, &root_, &cancel_)
        })?;
        let cancelled = cancel.cancelled();
        let io = match futures::executor::block_on(futures::future::select(
            started,
            Box::pin(cancelled),
        )) {
            Either::Left((Ok(started), _)) => started?,
            Either::Left((Err(oneshot::Canceled), _)) => {
                return Err(io::Error::other("the launch's thread ended"));
            }
            Either::Right(_) => return Err(interrupted()),
        };
        // Started just as it was stopped: dropping its exit ends it.
        if cancel.is_cancelled() {
            return Err(interrupted());
        }
        let (Some(stdin), Some(stdout)) = (io.stdin, io.stdout) else {
            return Err(io::Error::other("the server's stdio wasn't piped"));
        };
        let process = RemoteServer::new(io.exited, io.kill, &spec.name)?;
        Ok(ServerIo {
            input: Box::pin(blocking::Unblock::new(stdin)),
            output: Box::pin(blocking::Unblock::new(stdout)),
            stderr: (io.stderr).map(|stderr| {
                Box::pin(blocking::Unblock::new(stderr)) as Pin<Box<dyn futures::AsyncRead + Send>>
            }),
            process: Box::new(process),
        })
    }

    /// Whether the host has the command: a bare one found by its `which`
    /// (on the spec's own `PATH`, if it sets one, by a shell there), and
    /// one with a directory a file there, under the root if it's relative.
    /// A host that hasn't said within the bound ([`SERVER_FIND_WITHIN`]) doesn't
    /// have it.
    fn finds(&self, spec: &ServerSpec, root: &Path) -> bool {
        let (this, spec_, root_) = (self.clone(), spec.clone(), root.to_owned());
        let (sender, found) = std::sync::mpsc::channel();
        let asked = std::thread::Builder::new()
            .name("fe-lsp remote server lookup".into())
            .spawn(move || {
                let _ = sender.send(this.found(&spec_, &root_));
            });
        asked.is_ok() && found.recv_timeout(self.find_within).unwrap_or(false)
    }
}

/// The `PATH` the spec sets, its last.
fn spec_path(spec: &ServerSpec) -> Option<&str> {
    (spec.env.iter().rev())
        .find(|(name, _)| name == "PATH")
        .map(|(_, path)| path.as_str())
}

/// A name with no `/`, looked up on a `PATH`. The host is unix's, whose
/// only separator is `/`, whatever this machine's are.
fn is_bare(command: &Path) -> bool {
    !command.as_os_str().as_encoded_bytes().contains(&b'/')
}

/// A server running on the host: its signals, and its exit, which a thread
/// of its own waits for and reaps.
struct RemoteServer {
    kill: Arc<dyn ProcessKill>,
    reaped: oneshot::Receiver<ExitInfo>,
    exit: Option<ExitInfo>,
}

impl RemoteServer {
    fn new(
        mut exited: Box<dyn ProcessExit>,
        kill: Arc<dyn ProcessKill>,
        name: &str,
    ) -> io::Result<Self> {
        let (sender, reaped) = oneshot::channel();
        let name = name.to_owned();
        std::thread::Builder::new()
            .name("fe-lsp remote server wait".into())
            .spawn(move || {
                // Until it exits, is killed, or the link goes.
                let exit = match exited.wait() {
                    Ok(status) => exit_info(status),
                    Err(error) => {
                        log::warn!("waiting for language server {name} on the host: {error}");
                        ExitInfo::default()
                    }
                };
                let _ = sender.send(exit);
            })?;
        Ok(Self {
            kill,
            reaped,
            exit: None,
        })
    }
}

#[cfg(unix)]
fn exit_info(status: std::process::ExitStatus) -> ExitInfo {
    use std::os::unix::process::ExitStatusExt as _;
    ExitInfo {
        code: status.code(),
        signal: status.signal(),
    }
}

#[cfg(not(unix))]
fn exit_info(status: std::process::ExitStatus) -> ExitInfo {
    ExitInfo {
        code: status.code(),
        signal: None,
    }
}

impl ServerProcess for RemoteServer {
    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        Box::pin(async move {
            if let Some(exit) = self.exit {
                return exit;
            }
            let exit = (&mut self.reaped).await.unwrap_or_default();
            self.exit = Some(exit);
            exit
        })
    }

    /// Kills its tree on the host; the wait reaps it.
    fn kill(&mut self) {
        self.kill.kill();
    }

    // `pid` is none: the process isn't on this machine.
}

impl Drop for RemoteServer {
    /// Ends what's left of it, as dropping a local server does, without
    /// waiting for the host: the wait reaps it.
    fn drop(&mut self) {
        if self.exit.is_none() {
            self.kill.kill();
        }
    }
}
