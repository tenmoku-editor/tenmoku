//! [`ProcessHost`]: programs run on a host (D § 5), and [`LocalProcess`],
//! its local impl, today's spawning moved here: each program a tree of its
//! own (kiln-core's [`ProcessTree`]: a process group on Unix, a job object
//! on Windows), ended together.
//!
//! A program is reaped only through its [`ProcessExit`] ([`wait`],
//! [`kill`], [`cancel_within`], or dropping it), and its [`ProcessKill`]
//! signals nothing after that, so on Unix the group's id can't pass to
//! another process while a handle may still signal it.
//!
//! [`wait`]: ProcessExit::wait
//! [`kill`]: ProcessExit::kill
//! [`cancel_within`]: ProcessExit::cancel_within

use std::{
    ffi::{OsStr, OsString},
    fmt,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
    sync::Arc,
    thread,
    time::Duration,
};

#[cfg(unix)]
use crate::pty::LinkWatch;
use kiln_core::platform::{ProcessTree, TreeHandle};
#[cfg(unix)]
use std::os::fd::{AsRawFd, RawFd};

/// What becomes of a program's stdin or stdout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pipe {
    /// Closed: the program reads its end at once, and what it writes goes
    /// nowhere.
    #[default]
    Null,
    /// A pipe, handed back in [`ProcessIo`].
    Piped,
}

/// What becomes of a program's stderr.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrPipe {
    /// What it writes goes nowhere.
    #[default]
    Null,
    /// A pipe of its own, handed back in [`ProcessIo`].
    Piped,
    /// Wherever stdout goes: into stdout's pipe, if it's piped, so lines
    /// written to the two read in the order they were written. There's no
    /// stderr in the [`ProcessIo`] then.
    Stdout,
}

/// What a program's standard streams are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcStdio {
    pub stdin: Pipe,
    pub stdout: Pipe,
    pub stderr: ErrPipe,
}

/// A program to run on a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcSpec {
    /// The program, looked up on the `PATH` it's given if it's a bare name.
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Set over the host's own environment.
    pub env: Vec<(OsString, OsString)>,
    /// Where it runs.
    pub cwd: PathBuf,
    pub stdio: ProcStdio,
}

impl ProcSpec {
    /// This, with `PATH` the login shell's on `host` ([`ProcessHost::login_path`]),
    /// unless its `env` sets one or the host has none: then it's looked up on
    /// the host's own `PATH`, as it gets it.
    pub fn on_login_path(mut self, host: &dyn ProcessHost) -> Self {
        if !self.env.iter().any(|(name, _)| name == "PATH")
            && let Some(path) = host.login_path()
        {
            self.env.insert(0, ("PATH".into(), path));
        }
        self
    }
}

/// A program's exit, which this owns: it's reaped only through this, and
/// dropping this ends what's left of its tree and reaps it.
pub trait ProcessExit: Send {
    /// Its status if it has exited, without waiting or reaping it. What it
    /// started may still run.
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    /// Waits for it to exit, kills what it left running, and reaps it. A
    /// program reading its stdin to the end needs that closed first.
    fn wait(&mut self) -> io::Result<ExitStatus>;

    /// Kills its whole tree at once and reaps it: its status, a signal
    /// unless it had exited. Once it's reaped, this, [`Self::wait`] and
    /// [`Self::cancel_within`] signal nothing and give the same status.
    fn kill(&mut self) -> io::Result<ExitStatus>;

    /// Asks its tree to end, kills it if anything of it still runs `grace`
    /// later, and reaps it. Returns as soon as nothing of it runs.
    fn cancel_within(&mut self, grace: Duration) -> io::Result<ExitStatus>;
}

/// Signals a program's tree from any thread, while its [`ProcessExit`] is
/// owned elsewhere. Each is false, and sends nothing, once the program is
/// reaped.
pub trait ProcessKill: Send + Sync {
    /// Asks the tree to end: `SIGTERM` on Unix. Windows has no such request
    /// for a program with no console, so there the tree is killed.
    fn terminate(&self) -> bool;

    /// Kills the whole tree, and the program itself should it have left
    /// its group, as [`ProcessExit::kill`] does.
    fn kill(&self) -> bool;

    /// Interrupts the tree, as Ctrl-C at a terminal does: `SIGINT` on Unix.
    /// Windows has none to send a program with no console: false there.
    fn interrupt(&self) -> bool;
}

/// A program started on a host: its pipes, as its [`ProcStdio`] asked for
/// them, its exit and its signals.
pub struct ProcessIo {
    pub stdin: Option<Box<dyn Write + Send>>,
    pub stdout: Option<Box<dyn Read + Send>>,
    pub stderr: Option<Box<dyn Read + Send>>,
    /// The pipe `stdout` reads, on Unix, for a reader that waits for it
    /// beside something else (`poll`), so its wait can be cut short and the
    /// pipe let go. It's open while `stdout` is held, and is only waited
    /// on: reading it is `stdout`'s. `None` for a stream that isn't a pipe
    /// of this process's, as a remote host's aren't.
    #[cfg(unix)]
    pub stdout_fd: Option<RawFd>,
    /// `stderr`'s pipe, as `stdout_fd` is `stdout`'s.
    #[cfg(unix)]
    pub stderr_fd: Option<RawFd>,
    /// Has a watch told what becomes of the link `stdout` is reached over,
    /// as a pty's is ([`crate::PtyControl::watch_link`]): `None` for a
    /// program with no link to lose. Call it before the first read. The
    /// watch is called by the thread reading `stdout`, from inside a read,
    /// so only while one is made: at a
    /// [`Gap`](crate::LinkNotice::Gap), after every byte before it has been
    /// returned and before any after it. The program runs on. With no watch
    /// registered, a gap fails that read and every one after it, so output
    /// with a hole in it is never taken for whole.
    #[cfg(unix)]
    pub stdout_link: Option<Box<dyn FnOnce(LinkWatch) + Send>>,
    /// `stderr`'s link, as `stdout_link` is `stdout`'s.
    #[cfg(unix)]
    pub stderr_link: Option<Box<dyn FnOnce(LinkWatch) + Send>>,
    pub exited: Box<dyn ProcessExit>,
    pub kill: Arc<dyn ProcessKill>,
    /// Its process id on the host, which is its group's on Unix.
    pub pid: u32,
}

impl ProcessIo {
    /// Closes its stdin, reads its stdout and stderr to their ends, and
    /// waits for it, as [`Command::output`] does: what it wrote to a stream
    /// that isn't piped is empty.
    pub fn output(mut self) -> io::Result<Output> {
        drop(self.stdin.take());
        let stderr = self.stderr.take().map(|mut stderr| {
            thread::Builder::new()
                .name("process stderr".into())
                .spawn(move || {
                    let mut bytes = Vec::new();
                    stderr.read_to_end(&mut bytes).map(|_| bytes)
                })
        });
        let mut stdout = Vec::new();
        if let Some(pipe) = self.stdout.as_mut() {
            pipe.read_to_end(&mut stdout)?;
        }
        let stderr = match stderr {
            None => Vec::new(),
            Some(reader) => reader?
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("the stderr reader panicked")))?,
        };
        let status = self.exited.wait()?;
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }
}

impl fmt::Debug for ProcessIo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessIo")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// A host's programs.
pub trait ProcessHost: Send + Sync {
    /// Starts `spec`, as a tree of its own: an error if it couldn't start,
    /// which leaves nothing running.
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo>;

    /// The file a bare `program` names, as a shell on the host would find it
    /// on [`Self::login_path`] (on the host's own `PATH` if that's `None`):
    /// `None` if it's found nowhere. A program with a directory is as given.
    fn which(&self, program: &OsStr) -> Option<PathBuf>;

    /// The `PATH` the host's login shell has, which bare programs are looked
    /// up on: `None` if it has none, or it couldn't be read.
    fn login_path(&self) -> Option<OsString>;
}

/// A login shell, as [`LocalProcess`] looks programs up: fe-lsp's
/// `LoginPath`, which this crate can't depend on, so it's handed in
/// ([`LocalProcess::with_login_shell`]).
pub trait LoginShell: Send + Sync {
    /// Its `PATH`: `None` if it has none, or it couldn't be read.
    fn path(&self) -> Option<OsString>;

    /// The file the bare name `program` names on [`Self::path`], or on this
    /// process's `PATH` if that's `None`.
    fn which(&self, program: &OsStr) -> Option<PathBuf>;
}

/// This machine's programs: each started as a [`ProcessTree`]. With no
/// [`LoginShell`] it knows no login `PATH`, and finds no bare program.
#[derive(Clone, Default)]
pub struct LocalProcess {
    login: Option<Arc<dyn LoginShell>>,
}

impl LocalProcess {
    /// Programs looked up as `login` looks them up.
    pub fn with_login_shell(login: Arc<dyn LoginShell>) -> Self {
        Self { login: Some(login) }
    }
}

impl fmt::Debug for LocalProcess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalProcess")
            .field("login", &self.login.is_some())
            .finish()
    }
}

impl ProcessHost for LocalProcess {
    fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
        let mut command = Command::new(&spec.program);
        command
            .args(&spec.args)
            .current_dir(&spec.cwd)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
            .stdin(stdio(spec.stdio.stdin));
        // The merged pipe's reading end: its writing end is the program's,
        // both its stdout and its stderr.
        let merged = match (spec.stdio.stdout, spec.stdio.stderr) {
            (Pipe::Piped, ErrPipe::Stdout) => {
                let (reader, writer) = io::pipe()?;
                command.stdout(writer.try_clone()?).stderr(writer);
                Some(reader)
            }
            (stdout, stderr) => {
                let stderr = match stderr {
                    ErrPipe::Piped => Pipe::Piped,
                    ErrPipe::Null | ErrPipe::Stdout => Pipe::Null,
                };
                command.stdout(stdio(stdout)).stderr(stdio(stderr));
                None
            }
        };
        let mut tree = ProcessTree::spawn(&mut command)?;
        // Its copies of the merged pipe's writing end: the reader sees the
        // pipe close once the program's have.
        drop(command);
        let stdin = tree
            .take_stdin()
            .map(|pipe| Box::new(pipe) as Box<dyn Write + Send>);
        let stdout = match merged {
            Some(reader) => Some(PipeOut::new(reader)),
            None => tree.take_stdout().map(PipeOut::new),
        };
        let stderr = tree.take_stderr().map(PipeOut::new);
        Ok(ProcessIo {
            stdin,
            #[cfg(unix)]
            stdout_fd: stdout.as_ref().map(|pipe| pipe.fd),
            #[cfg(unix)]
            stderr_fd: stderr.as_ref().map(|pipe| pipe.fd),
            #[cfg(unix)]
            stdout_link: None,
            #[cfg(unix)]
            stderr_link: None,
            stdout: stdout.map(|pipe| pipe.reader),
            stderr: stderr.map(|pipe| pipe.reader),
            kill: Arc::new(LocalKill(tree.handle())),
            pid: tree.id(),
            exited: Box::new(LocalExit(tree)),
        })
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        let path = Path::new(program);
        if path.components().count() > 1 || path.has_root() {
            return Some(path.to_owned());
        }
        self.login.as_ref()?.which(program)
    }

    fn login_path(&self) -> Option<OsString> {
        self.login.as_ref()?.path()
    }
}

/// A pipe's reader, and on Unix its fd.
struct PipeOut {
    reader: Box<dyn Read + Send>,
    #[cfg(unix)]
    fd: RawFd,
}

impl PipeOut {
    #[cfg(unix)]
    fn new(pipe: impl Read + Send + AsRawFd + 'static) -> Self {
        Self {
            fd: pipe.as_raw_fd(),
            reader: Box::new(pipe),
        }
    }

    #[cfg(not(unix))]
    fn new(pipe: impl Read + Send + 'static) -> Self {
        Self {
            reader: Box::new(pipe),
        }
    }
}

fn stdio(pipe: Pipe) -> Stdio {
    match pipe {
        Pipe::Null => Stdio::null(),
        Pipe::Piped => Stdio::piped(),
    }
}

/// A local program's exit: its [`ProcessTree`].
struct LocalExit(ProcessTree);

impl ProcessExit for LocalExit {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }

    fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.wait()
    }

    fn kill(&mut self) -> io::Result<ExitStatus> {
        self.0.kill()
    }

    fn cancel_within(&mut self, grace: Duration) -> io::Result<ExitStatus> {
        self.0.cancel_within(grace)
    }
}

/// A local program's signals: its tree's [`TreeHandle`].
struct LocalKill(TreeHandle);

impl ProcessKill for LocalKill {
    fn terminate(&self) -> bool {
        self.0.terminate()
    }

    fn kill(&self) -> bool {
        self.0.kill()
    }

    fn interrupt(&self) -> bool {
        self.0.interrupt()
    }
}

#[cfg(all(test, unix))]
#[path = "process_tests.rs"]
mod tests;
