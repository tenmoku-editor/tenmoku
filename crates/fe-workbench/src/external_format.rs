//! Running an external formatter over a document's text: `[formatters.<language>]`
//! in the settings. This is the run alone; nothing here chooses a formatter,
//! touches a buffer or holds the folder's trust, which are its caller's.
//!
//! [`format_text`] builds the command, runs it through a [`Runner`], and
//! answers with the one edit that turns the text into the output, or `None`
//! if there is nothing to change. It changes nothing itself, so any error
//! leaves the buffer as it was.
//!
//! # The command
//!
//! `{file}` in any word of the command, the program too, and wherever in the
//! word it falls (`--stdin-filepath={file}`), stands for:
//!
//! - a saved buffer's path, with `stdin = true`: the text goes to the
//!   program's stdin and its stdout is the result;
//! - a temporary copy of the text, with `stdin = false`, which the program
//!   rewrites and which is then read back. The copy has the buffer's file
//!   name, so its extension, in a directory of its own that only this user can
//!   read under the system's temporary directory, and all of that goes when
//!   the run ends, however it ends. A file-only tool has no copy to rewrite if
//!   its command has no `{file}`, and so reports no change;
//! - an unsaved buffer's placeholder, `untitled.<extension>` under the project
//!   root if there is one. An unsaved buffer always uses stdin, whatever
//!   `stdin` says: nothing on disk has its name, which is only a hint such as
//!   prettier's for choosing a parser.
//!
//! The program runs in the buffer's directory, or the project root for an
//! unsaved buffer, so it finds its config as it would from a terminal.
//!
//! # How a run ends
//!
//! [`FormatError::NotFound`] means the program doesn't exist, which its caller
//! may take as a cue to fall back without telling anyone. Everything else that
//! goes wrong is [`FormatError::Failed`], with what to show: a nonzero exit,
//! output that isn't UTF-8, no output at all from text that isn't blank (a
//! tool that formats in place, misconfigured, would otherwise empty the
//! buffer), a program it may not run, a copy that's no longer a regular file.
//! Past `timeout_ms`, counted over the run and reading back its copy,
//! [`format_text`] drops the run, which for [`ProcessRunner`] stops the child,
//! and answers [`FormatError::TimedOut`].
//!
//! # The real runner
//!
//! [`HostRunner`] starts the program on a [`ProcessHost`], a window's
//! ([`ProcessRunner`] on this machine's). A bare program is looked up with
//! [`LoginPath::resolve`](fe_lsp::LoginPath::resolve) on the host's login
//! `PATH`, as the language servers do: the login shell's, so a Dock launch
//! finds what a terminal does, with its relative entries skipped, so a `PATH`
//! holding `.` can't run a `prettier` a cloned repository ships. The first run
//! may be the one that starts that shell, and pays for it out of its
//! `timeout_ms`.
//!
//! Each run waits on a thread of its own, not an executor worker: the timer
//! that ends a hung run needs a worker, so hung runs mustn't hold them all.
//!
//! The program runs as a tree of its own on the host, as `npx` and the like
//! leave children of their own behind ([`ProcessHost::spawn`]). Dropping the
//! run cancels the tree on a thread of its own: `SIGTERM`, then after
//! [`GRACE`] `SIGKILL` ([`ProcessExit::cancel_within`]). Once its stdout and
//! stderr have ended, the program is waited for on a thread of its own, and
//! what it leaves running is killed ([`ProcessExit::wait`]); a drop then kills
//! the tree at once, as it has nothing more to say. A process that left the tree while
//! holding the pipes open, as a formatter's daemon might, looks like one still
//! running: the run ends at its timeout. Nothing here stops a run as the app
//! quits: its caller has to drop the run for that.
//!
//! [`ProcessExit::cancel_within`]: fe_host::ProcessExit::cancel_within
//! [`ProcessExit::wait`]: fe_host::ProcessExit::wait

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, DirBuilder};
use std::future::Future;
use std::io::{self, Read, Write as _};
use std::ops::Range;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::run_process::{GRACE, SystemLoginShell};
use fe_config::FormatterSettings;
use fe_host::{ErrPipe, LocalProcess, Pipe, ProcSpec, ProcStdio, ProcessHost, ProcessIo};
use fe_lsp::LoginPath;
use futures::future::{Either, select};
use gpui::BackgroundExecutor;
use kiln_l10n::{tr, verbatim};

/// What a command's words hold for the file.
const FILE_PLACEHOLDER: &str = "{file}";
/// An unsaved buffer's name, and a temporary copy's if its path has none.
const UNTITLED: &str = "untitled";
/// The most stdout, or stderr, a run may write, and the longest a rewritten
/// copy may be: what a formatter of a file that fits in a buffer has no reason
/// to pass, and what bounds the memory a runaway one takes.
pub const OUTPUT_LIMIT: usize = 64 << 20;
/// How many names a temporary directory tries before giving up.
const TEMP_ATTEMPTS: u32 = 100;

/// One run of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Where it runs; `None` for wherever this process is.
    pub cwd: Option<PathBuf>,
    /// Its stdin; `None` for none.
    pub stdin: Option<Vec<u8>>,
}

/// How a run that started ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOutput {
    /// Its exit code; `None` if a signal ended it.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs a program. The seam [`format_text`] runs through, so nothing that
/// tests it needs a process.
pub trait Runner {
    /// Runs `spec`. An error of kind [`io::ErrorKind::NotFound`] means the
    /// program doesn't exist, and no other failure may use that kind. Dropping
    /// the future stops the run.
    fn run(&self, spec: RunSpec) -> Pin<Box<dyn Future<Output = io::Result<RunOutput>>>>;
}

/// Where the text being formatted lives.
#[derive(Clone, Copy, Debug)]
pub enum BufferPath<'a> {
    /// A saved buffer's absolute path.
    Saved(&'a Path),
    /// A buffer not yet saved.
    Unsaved {
        /// The project's root, if there is one.
        root: Option<&'a Path>,
        /// Its language's file extension, for the placeholder's name.
        extension: Option<&'a str>,
    },
}

impl BufferPath<'_> {
    /// Where the program runs.
    fn working_dir(self) -> Option<PathBuf> {
        match self {
            BufferPath::Saved(path) => path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_owned),
            BufferPath::Unsaved { root, .. } => root.map(Path::to_owned),
        }
    }
}

/// Why a formatter gave no text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatError {
    /// The program doesn't exist.
    NotFound(String),
    /// It ran and failed, or could not be run: `stderr_line` says why, in its
    /// own first line on stderr when it wrote one.
    Failed {
        program: String,
        stderr_line: String,
    },
    /// It ran past `timeout_ms`, and was stopped.
    TimedOut { program: String, timeout_ms: u64 },
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::NotFound(program) => {
                let said = tr!("workbench-workbench-format-not-found", program = program);
                f.write_str(&said)
            }
            FormatError::Failed {
                program,
                stderr_line,
            } => write!(f, "{}: {}", program, stderr_line),
            FormatError::TimedOut {
                program,
                timeout_ms,
            } => {
                let ms = *timeout_ms;
                let said = tr!(
                    "workbench-workbench-format-timed-out",
                    program = program,
                    ms = ms
                );
                f.write_str(&said)
            }
        }
    }
}

impl std::error::Error for FormatError {}

/// Runs `settings`'s command over `text`, the contents of `buffer`, on
/// `runner`, within `settings.timeout_ms` by `executor`'s timer. Answers the
/// edit that makes `text` the formatted text ([`diff_to_edit`]), `None` for
/// none; see the module docs.
pub async fn format_text(
    runner: &dyn Runner,
    executor: &BackgroundExecutor,
    settings: &FormatterSettings,
    buffer: BufferPath<'_>,
    text: &str,
) -> Result<Option<(Range<usize>, String)>, FormatError> {
    let Some(program) = settings.command.first() else {
        return Err(FormatError::Failed {
            program: String::new(),
            stderr_line: tr!("workbench-workbench-format-empty").into(),
        });
    };
    let failed = |stderr_line: String| FormatError::Failed {
        program: program.clone(),
        stderr_line,
    };

    let copy = match buffer {
        BufferPath::Saved(path) if !settings.stdin => {
            let name = path.file_name().unwrap_or(OsStr::new(UNTITLED)).to_owned();
            let bytes = text.as_bytes().to_vec();
            let copy = executor
                .spawn(async move { TempCopy::new(&name, &bytes) })
                .await
                .map_err(|error| {
                    let error = error.to_string();
                    failed(tr!("workbench-workbench-format-cant-copy", error = error).into())
                })?;
            Some(copy)
        }
        _ => None,
    };
    let file = match (&copy, buffer) {
        (Some(copy), _) => copy.file.clone(),
        (None, BufferPath::Saved(path)) => path.to_owned(),
        (None, BufferPath::Unsaved { root, extension }) => placeholder(root, extension),
    };
    let mut words = settings.command.iter().map(|word| expand(word, &file));
    let spec = RunSpec {
        program: words.next().unwrap_or_default(),
        args: words.collect(),
        cwd: buffer.working_dir(),
        stdin: copy.is_none().then(|| text.as_bytes().to_vec()),
    };

    // One deadline, over the run and reading back what it wrote.
    let copied = copy.as_ref().map(|copy| copy.file.clone());
    let timer = executor.timer(Duration::from_millis(settings.timeout_ms));
    let result = pin!(async {
        let output = match runner.run(spec).await {
            Ok(output) => output,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(FormatError::NotFound(program.clone()));
            }
            Err(error) => return Err(failed(error.to_string())),
        };
        if output.code != Some(0) {
            return Err(failed(failure_line(&output)));
        }
        match copied {
            Some(file) => executor
                .spawn(async move { read_limited(&file) })
                .await
                .map_err(|error| {
                    let error = error.to_string();
                    failed(tr!("workbench-workbench-format-cant-read-copy", error = error).into())
                }),
            None => Ok(output.stdout),
        }
    });
    let formatted = match select(timer, result).await {
        Either::Left(_) => {
            return Err(FormatError::TimedOut {
                program: program.clone(),
                timeout_ms: settings.timeout_ms,
            });
        }
        Either::Right((formatted, _)) => formatted?,
    };
    if formatted.len() > OUTPUT_LIMIT {
        return Err(failed(too_much_output()));
    }
    let formatted = String::from_utf8(formatted)
        .map_err(|_| failed(tr!("workbench-workbench-format-not-utf8").into()))?;
    if formatted.is_empty() && !text.trim().is_empty() {
        return Err(failed(tr!("workbench-workbench-format-no-output").into()));
    }
    Ok(diff_to_edit(text, &formatted))
}

/// The one edit that makes `old` into `new`: `(range in old, its new text)`,
/// the common prefix and suffix left out, on char boundaries, so carets and
/// folds past it survive. `None` if they're equal.
pub fn diff_to_edit(old: &str, new: &str) -> Option<(Range<usize>, String)> {
    if old == new {
        return None;
    }
    let (old_bytes, new_bytes) = (old.as_bytes(), new.as_bytes());
    let mut prefix = (old_bytes.iter().zip(new_bytes))
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    // Only what's left after the prefix, so the two can't overlap.
    let (old_rest, new_rest) = (&old_bytes[prefix..], &new_bytes[prefix..]);
    let mut suffix = (old_rest.iter().rev().zip(new_rest.iter().rev()))
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    Some((
        prefix..old.len() - suffix,
        new[prefix..new.len() - suffix].to_owned(),
    ))
}

/// `word` with each `{file}` as `file`, which needn't be UTF-8.
fn expand(word: &str, file: &Path) -> OsString {
    let mut pieces = word.split(FILE_PLACEHOLDER);
    let mut expanded = OsString::from(pieces.next().unwrap_or_default());
    for piece in pieces {
        expanded.push(file);
        expanded.push(piece);
    }
    expanded
}

/// What `{file}` is for an unsaved buffer.
fn placeholder(root: Option<&Path>, extension: Option<&str>) -> PathBuf {
    let name = match extension.map(|extension| extension.trim_start_matches('.')) {
        Some(extension) if !extension.is_empty() => format!("{UNTITLED}.{extension}"),
        _ => UNTITLED.to_owned(),
    };
    root.map_or_else(|| PathBuf::from(&name), |root| root.join(&name))
}

/// A failed run's first line on stderr that isn't blank, or else how it ended.
fn failure_line(output: &RunOutput) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr.lines().map(str::trim).find(|line| !line.is_empty());
    match (line, output.code) {
        (Some(line), _) => line.to_owned(),
        (None, Some(code)) => tr!("workbench-workbench-format-exited", code = code).into(),
        (None, None) => tr!("workbench-workbench-format-killed").into(),
    }
}

fn too_much_output() -> String {
    tr!(
        "workbench-workbench-format-too-much",
        limit = OUTPUT_LIMIT >> 20
    )
    .into()
}

/// `file`, up to one byte past [`OUTPUT_LIMIT`], if it's a regular file. A tool
/// may have left anything there: opening without blocking means a FIFO with no
/// writer can't hold a worker thread, and it's then refused for what it is.
fn read_limited(file: &Path) -> io::Result<Vec<u8>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NONBLOCK);
    let file = options.open(file)?;
    if !file.metadata()?.is_file() {
        let said = tr!("workbench-workbench-format-not-a-file");
        return Err(io::Error::other(said.to_string()));
    }
    let mut read = Vec::new();
    file.take(OUTPUT_LIMIT as u64 + 1).read_to_end(&mut read)?;
    Ok(read)
}

/// A copy of a buffer's text for a tool to rewrite, in a directory only this
/// user can read, as the system's temporary directory is anyone's. Both go when
/// this does.
struct TempCopy {
    dir: PathBuf,
    file: PathBuf,
}

impl TempCopy {
    fn new(name: &OsStr, text: &[u8]) -> io::Result<TempCopy> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temp = std::env::temp_dir();
        for _ in 0..TEMP_ATTEMPTS {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = temp.join(format!("tenmoku-format-{}-{number}", std::process::id()));
            // Fails rather than follow anything already there.
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = DirBuilder::new();
            // Windows keeps the temporary directory's own restrictions: a
            // user's is in their profile.
            #[cfg(unix)]
            builder.mode(0o700);
            match builder.create(&dir) {
                Ok(()) => {
                    let copy = TempCopy {
                        file: dir.join(name),
                        dir,
                    };
                    fs::write(&copy.file, text)?;
                    return Ok(copy);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other(
            tr!("workbench-workbench-format-names-taken").to_string(),
        ))
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.dir) {
            log::warn!(
                "couldn't remove the formatter's copy {}: {error}",
                self.dir.display()
            );
        }
    }
}

/// The [`Runner`] that starts real processes on a host, a window's; see the
/// module docs.
#[derive(Clone)]
pub struct HostRunner(Arc<dyn ProcessHost>);

impl HostRunner {
    /// Runs programs on `host`.
    pub fn new(host: Arc<dyn ProcessHost>) -> Self {
        Self(host)
    }
}

impl Runner for HostRunner {
    fn run(&self, spec: RunSpec) -> Pin<Box<dyn Future<Output = io::Result<RunOutput>>>> {
        let host = self.0.clone();
        on_own_thread(move |stopped| run_process(&*host, spec, stopped))
    }
}

/// A [`HostRunner`] on this machine, which looks programs up on the login
/// shell's `PATH`, as a local window's host does.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessRunner;

impl Runner for ProcessRunner {
    fn run(&self, spec: RunSpec) -> Pin<Box<dyn Future<Output = io::Result<RunOutput>>>> {
        let local = LocalProcess::with_login_shell(Arc::new(SystemLoginShell));
        HostRunner::new(Arc::new(local)).run(spec)
    }
}

/// Runs `work`, which blocks, on a thread of its own, and answers what it does.
/// Dropping the future sets the [`Stop`] `work` is given, which it has to heed
/// to stop. Not on the executor's workers: there are few of them, and the timer
/// that would stop a hung run needs one, so enough hung runs at once could
/// never time out.
pub(crate) fn on_own_thread<T: Send + 'static>(
    work: impl FnOnce(&Stop) -> io::Result<T> + Send + 'static,
) -> Pin<Box<dyn Future<Output = io::Result<T>>>> {
    let stop = StopOnDrop(Stop::default());
    let stopped = stop.0.clone();
    let (sender, answer) = async_channel::bounded(1);
    let thread = thread::Builder::new()
        .name(verbatim!("external formatter").into())
        .spawn(move || {
            // There's room for the one answer, and nobody to tell if it's
            // no longer wanted.
            let _ = sender.send_blocking(work(&stopped));
        });
    Box::pin(async move {
        let _stop = stop;
        thread?;
        answer.recv().await.unwrap_or_else(|_| {
            let said = tr!("workbench-workbench-format-no-answer");
            Err(io::Error::other(said.to_string()))
        })
    })
}

/// Sets its stop as it goes, which is how a blocked thread hears of a drop.
struct StopOnDrop(Stop);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.set();
    }
}

/// A stop, set once from any thread, that work blocked on something else
/// hears of at once: setting it calls what [`Self::on_set`] left it.
#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<StopState>);

#[derive(Default)]
struct StopState {
    set: AtomicBool,
    then: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Stop {
    /// Sets it, and calls what [`Self::on_set`] left, if it hasn't been.
    pub(crate) fn set(&self) {
        self.0.set.store(true, Ordering::SeqCst);
        let then = self.then().take();
        if let Some(then) = then {
            then();
        }
    }

    /// Whether it's set.
    pub(crate) fn is_set(&self) -> bool {
        self.load(Ordering::SeqCst)
    }

    /// Whether it's set, read as an atomic flag is.
    pub(crate) fn load(&self, order: Ordering) -> bool {
        self.0.set.load(order)
    }

    /// Calls `then` as it's set, or at once if it is: in place of what an
    /// earlier call left.
    pub(crate) fn on_set(&self, then: impl FnOnce() + Send + 'static) {
        let mut slot = self.then();
        if self.is_set() {
            drop(slot);
            return then();
        }
        *slot = Some(Box::new(then));
    }

    fn then(&self) -> std::sync::MutexGuard<'_, Option<Box<dyn FnOnce() + Send>>> {
        (self.0.then.lock()).unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `spec` on `host` to its end, blocking, until `stopped` is set: see
/// [`run_capped`].
fn run_process(host: &dyn ProcessHost, spec: RunSpec, stopped: &Stop) -> io::Result<RunOutput> {
    let login = LoginPath::system();
    let path = host.login_path();
    let cwd = spec.cwd.as_deref().unwrap_or(Path::new(""));
    let program = resolve_program(login, Path::new(&spec.program), path.as_deref(), cwd)?;
    let run = ProcSpec {
        program: program.into_os_string(),
        args: spec.args,
        env: Vec::new(),
        // Wherever this process is, for none.
        cwd: match &spec.cwd {
            Some(cwd) => cwd.clone(),
            None => std::env::current_dir()?,
        },
        stdio: ProcStdio {
            stdin: match spec.stdin {
                Some(_) => Pipe::Piped,
                None => Pipe::Null,
            },
            stdout: Pipe::Piped,
            stderr: ErrPipe::Piped,
        },
    };
    let run = run.on_login_path(host);
    if stopped.is_set() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let io = host.spawn(run).map_err(|error| match &spec.cwd {
        // Spawning says the same of a directory that's gone as of a missing
        // program, which is the one thing NotFound may mean.
        Some(cwd) if error.kind() == io::ErrorKind::NotFound && !cwd.is_dir() => {
            let path = cwd.display().to_string();
            io::Error::other(
                tr!("workbench-workbench-format-no-directory", path = path).to_string(),
            )
        }
        _ => error,
    })?;
    match run_capped(io, spec.stdin, OUTPUT_LIMIT, stopped, None, || {}) {
        Capped::Exited {
            status,
            stdout,
            stderr,
        } => Ok(RunOutput {
            code: status?.code(),
            stdout,
            stderr,
        }),
        Capped::TooMuch => Err(io::Error::other(too_much_output())),
        Capped::Stopped | Capped::TimedOut => Err(io::ErrorKind::Interrupted.into()),
    }
}

/// What to run for `program`, by [`LoginPath::resolve`] on `path`, or the login
/// shell's `PATH` if that's `None`. Its answer of nothing is split in two: a
/// bare name that a directory it searches has as a file it may not run is
/// [`PermissionDenied`](io::ErrorKind::PermissionDenied), which someone should
/// hear about, and only one that's nowhere is
/// [`NotFound`](io::ErrorKind::NotFound).
pub(crate) fn resolve_program(
    login: &LoginPath,
    program: &Path,
    path: Option<&OsStr>,
    cwd: &Path,
) -> io::Result<PathBuf> {
    if let Some(resolved) = login.resolve(program, path, cwd) {
        return Ok(resolved);
    }
    let bare = !program
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .any(|&byte| std::path::is_separator(char::from(byte)));
    // The directories resolve searches: the same PATH, absolute entries only.
    let path = path
        .or_else(|| login.path())
        .map(OsStr::to_owned)
        .or_else(|| std::env::var_os("PATH"));
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let not_runnable = bare
        && path
            .iter()
            .flat_map(std::env::split_paths)
            .filter_map(|dir| match dir.strip_prefix("~") {
                Ok(rest) => Some(home.as_ref()?.join(rest)),
                Err(_) => dir.is_absolute().then_some(dir),
            })
            .any(|dir| dir.join(program).is_file());
    Err(match not_runnable {
        true => io::Error::new(
            io::ErrorKind::PermissionDenied,
            tr!("workbench-workbench-format-not-runnable").to_string(),
        ),
        false => io::ErrorKind::NotFound.into(),
    })
}

/// How [`run_capped`] ended.
#[derive(Debug)]
pub(crate) enum Capped {
    /// Its stdout and stderr ended, and it was reaped: its status, and what
    /// it wrote to each.
    Exited {
        status: io::Result<ExitStatus>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// Its [`Stop`] was set.
    Stopped,
    /// Its stdout or stderr passed the cap.
    TooMuch,
    /// It ran to its deadline.
    TimedOut,
}

/// What [`run_capped`] hears.
enum Heard {
    /// A stream ended: `over` if past the cap.
    Ended { over: bool },
    /// The program was reaped, once both streams had ended.
    Exited(io::Result<ExitStatus>),
    /// The stop was set.
    Stop,
}

/// Runs `io`, a program started with stdout and stderr piped, to its end,
/// blocking: `input` written to its stdin on a thread of its own (so a program
/// that writes before it has read everything can't block on it, and one that
/// stops reading closes the pipe), and stdout and stderr each read on one,
/// up to one byte past `limit`. Once both have ended it's waited for on a
/// thread of its own, which reaps it and kills what it left running
/// ([`ProcessExit::wait`](fe_host::ProcessExit::wait)), and it has ended once
/// that's done. If `stop` is set, a stream passes `limit` or `deadline` comes
/// first, its tree is cancelled within [`GRACE`] on a thread of its own, and
/// the readers are left to end as the pipes close, as a process that left the
/// tree may hold them open; once both streams have ended, the tree is killed
/// at once instead, as it has nothing more to say. `reaped` is called once
/// the program is reaped, however it ends.
pub(crate) fn run_capped(
    mut io: ProcessIo,
    input: Option<Vec<u8>>,
    limit: usize,
    stop: &Stop,
    deadline: Option<Instant>,
    reaped: impl FnOnce() + Send + 'static,
) -> Capped {
    if let (Some(mut stdin), Some(input)) = (io.stdin.take(), input) {
        thread::spawn(move || drop(stdin.write_all(&input)));
    }
    let (heard, hear) = mpsc::channel();
    let stdout = read_capped(io.stdout.take(), limit, heard.clone());
    let stderr = read_capped(io.stderr.take(), limit, heard.clone());
    let exits = heard.clone();
    stop.on_set(move || {
        let _ = heard.send(Heard::Stop);
    });
    let next = || match deadline {
        Some(deadline) => hear.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        None => hear.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    let mut open = 2;
    while open > 0 {
        let ended = match next() {
            Ok(Heard::Ended { over: false }) => {
                open -= 1;
                continue;
            }
            Ok(Heard::Ended { over: true }) => Capped::TooMuch,
            Ok(Heard::Stop) | Ok(Heard::Exited(_)) | Err(RecvTimeoutError::Disconnected) => {
                Capped::Stopped
            }
            Err(RecvTimeoutError::Timeout) => Capped::TimedOut,
        };
        let mut exited = io.exited;
        thread::spawn(move || {
            drop(exited.cancel_within(GRACE));
            reaped();
        });
        return ended;
    }
    let read = |reader: JoinHandle<Vec<u8>>| reader.join().unwrap_or_default();
    let (stdout, stderr) = (read(stdout), read(stderr));
    let mut exited = io.exited;
    thread::spawn(move || {
        let status = exited.wait();
        reaped();
        let _ = exits.send(Heard::Exited(status));
    });
    let ended = loop {
        match next() {
            Ok(Heard::Ended { .. }) => continue,
            // A stop that came as it exited still stops it.
            Ok(Heard::Exited(_)) if stop.is_set() => return Capped::Stopped,
            Ok(Heard::Exited(status)) => {
                return Capped::Exited {
                    status,
                    stdout,
                    stderr,
                };
            }
            Ok(Heard::Stop) | Err(RecvTimeoutError::Disconnected) => break Capped::Stopped,
            Err(RecvTimeoutError::Timeout) => break Capped::TimedOut,
        }
    };
    io.kill.kill();
    ended
}

/// Reads `pipe` to its end on a thread of its own, up to one byte past
/// `limit`, and tells `heard` it has ended, and whether past `limit`.
fn read_capped(
    pipe: Option<impl Read + Send + 'static>,
    limit: usize,
    heard: Sender<Heard>,
) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut read = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(limit as u64 + 1).read_to_end(&mut read);
        }
        let over = read.len() > limit;
        let _ = heard.send(Heard::Ended { over });
        read
    })
}
