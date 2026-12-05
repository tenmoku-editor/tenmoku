//! The launch seam (docs/decisions/lsp-client.md §3.1): fe-lsp never spawns
//! a process itself. It asks a [`ServerLauncher`] for a server's byte
//! streams, on the server's own thread.

use kiln_l10n::tr;
use std::ffi::{OsStr, OsString};
use std::future::Future;
#[cfg(unix)]
use std::hash::{BuildHasher, RandomState};
use std::io;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::{Component, Path, PathBuf};
use std::pin::{Pin, pin};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use futures::channel::oneshot;
use futures::future::{FutureExt, Shared};
use futures::{AsyncRead, AsyncWrite};
use kiln_core::platform::ProcessTree;
#[cfg(windows)]
use kiln_core::platform::TreeHandle;

use crate::python_env::{self, PythonEnvChoice};

/// What to start: from settings or supplied by the host.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerSpec {
    /// The server's name, e.g. "rust-analyzer". Names its thread and its
    /// status.
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    /// Set on top of the launcher's own environment.
    pub env: Vec<(String, String)>,
    /// fe-syntax language names the server handles.
    pub languages: Vec<String>,
    /// Sent as `initializationOptions`.
    pub initialization_options: Option<serde_json::Value>,
    /// Answers `workspace/configuration`: each item gets the value at its
    /// dotted `section` within this, or `null`.
    pub settings: serde_json::Value,
    pub readiness: ReadinessMode,
    /// Work-done progress token prefixes that don't hold back readiness.
    pub ready_ignores_progress: Vec<String>,
    pub unversioned_diagnostics: UnversionedDiagnostics,
    pub pull_diagnostics: PullDiagnostics,
    /// File or folder names that mark a project root, tried in priority
    /// order: a file outside the window's folder gets the nearest ancestor
    /// holding the first marker found anywhere up its tree.
    pub root_markers: Vec<String>,
    /// Whether the server adds to a language's main server rather than
    /// being it (docs/decisions/q5j03ax2af-lsp-add-on-servers.md §3).
    pub add_on: bool,
    /// The package (npm or other) that provides `command`, which a
    /// missing add-on's notice names.
    pub package: Option<String>,
    /// How to install `command`, such as `pip install pyrefly`, which the
    /// status of a server that wasn't found names after what was looked
    /// for. `None` (the default) names none.
    pub install: Option<String>,
    /// Whether the server runs only if its command is found, as the
    /// launcher's [`finds`](ServerLauncher::finds) says just before each
    /// launch: if it isn't, it's never launched and says nothing, no
    /// status but `Stopped(None)`, which no host shows for an add-on, and
    /// no error. ruff's, beside Python's server. `false` (the default)
    /// launches it, and a missing one stops with why.
    pub only_if_found: bool,
    /// Whether the server is asked for completions, if it offers them:
    /// `false` takes its `completionProvider` out of the capabilities it
    /// initializes with. ruff's, whose language's main server has them.
    /// `true` by default.
    pub completion: bool,
    /// Globs, relative to the server's root, of the files whose changes on
    /// disk it's told of with no registration of its own: a permanent
    /// `workspace/didChangeWatchedFiles` registration of each session. A
    /// path outside the root never matches.
    pub watch_files: Vec<String>,
    /// Globs, relative to the root, of the files and folders `watch_files`
    /// leaves out: a folder matching one leaves out everything under it.
    pub watch_excludes: Vec<String>,
    /// A JSON pointer into `settings` to an array of globs that replaces
    /// `watch_files`, read again each time the settings change.
    pub watch_files_from: Option<String>,
    /// As `watch_files_from`, for `watch_excludes`.
    pub watch_excludes_from: Option<String>,
    /// How often a host asks the server again for the answers it has
    /// cached of the documents it shows, so they catch up with an index
    /// that changes with no edit ([`LspManager::repoll_due`](crate::LspManager::repoll_due)).
    /// `None` (the default) never.
    pub repoll: Option<Duration>,
    /// For a server of Python's (`languages` holding `python`), the
    /// `lsp.python_environment` setting: the Python environment it runs
    /// in, absolute, under `~`, or relative to its root. Unset, the
    /// environment is `$VIRTUAL_ENV`, `<root>/.venv` or `<root>/venv`, the
    /// first with an interpreter (python_env.rs).
    pub python_environment: Option<PathBuf>,
    /// The dotted key in `settings` that `workspace/configuration` answers
    /// a Python server's environment's interpreter at, such as pyright's
    /// `python.pythonPath`, unless `settings` has a value there. `None`
    /// (the default) adds nothing.
    pub interpreter_setting: Option<String>,
    /// Whether each session's `initialize` carries the server's settings,
    /// as configured then, under `initializationOptions.settings`, unless
    /// the options already have a `settings` key: for a server that reads
    /// them there and never asks `workspace/configuration` (LemMinX).
    /// Changes after it still go by `didChangeConfiguration`. `false` (the
    /// default) sends the options as they are.
    pub settings_in_initialization_options: bool,
    /// The Python environment of this launch: on the spec fe-lsp hands a
    /// launcher, [`Chosen`](PythonEnvChoice::Chosen), the one it found for
    /// a server of Python's just before the launch (none, for any other).
    /// The server's settings name its interpreter and its host shows it
    /// ([`LspManager::python_env`](crate::LspManager::python_env)), so a
    /// launcher runs the server in it, as [`LocalLauncher`] does, rather
    /// than looking again. [`Find`](PythonEnvChoice::Find) (the default,
    /// on specs from settings or a host) has [`LocalLauncher`] find one.
    pub python_env_choice: PythonEnvChoice,
}

impl ServerSpec {
    /// The names of the built-in servers of Python's ([`serves_python`]),
    /// which run in a Python environment: a host's consent to a project's
    /// `lsp.python_environment` covers them.
    ///
    /// [`serves_python`]: crate::serves_python
    pub fn builtin_python_names() -> Vec<String> {
        crate::registry::builtin_specs()
            .into_iter()
            .filter(python_env::serves_python)
            .map(|spec| spec.name)
            .collect()
    }

    /// A spec running `command` with no arguments, environment, languages
    /// or settings, and the default modes.
    pub fn new(name: impl Into<String>, command: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            args: Vec::new(),
            env: Vec::new(),
            languages: Vec::new(),
            initialization_options: None,
            settings: serde_json::Value::Null,
            readiness: ReadinessMode::default(),
            ready_ignores_progress: Vec::new(),
            unversioned_diagnostics: UnversionedDiagnostics::default(),
            pull_diagnostics: PullDiagnostics::default(),
            root_markers: Vec::new(),
            add_on: false,
            package: None,
            install: None,
            only_if_found: false,
            completion: true,
            watch_files: Vec::new(),
            watch_excludes: Vec::new(),
            watch_files_from: None,
            watch_excludes_from: None,
            repoll: None,
            python_environment: None,
            interpreter_setting: None,
            settings_in_initialization_options: false,
            python_env_choice: PythonEnvChoice::Find,
        }
    }
}

/// How a server's readiness is decided (§3.4). Chosen before startup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadinessMode {
    /// rust-analyzer's `experimental/serverStatus` with `quiescent: true`.
    ServerStatus,
    /// `initialize` has answered and no work-done progress has been open
    /// for 500 ms.
    #[default]
    Progress,
}

/// What happens to a `publishDiagnostics` without a version (§4.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnversionedDiagnostics {
    /// Dropped: nothing fixes the text they were computed on.
    Drop,
    /// Decoded against the newest version in the incarnation's ring, the
    /// text the server was last sent, as VS Code shows them.
    Latest,
    /// [`Latest`](Self::Latest) while the session doesn't pull diagnostics,
    /// [`Drop`](Self::Drop) while it does: a pulling server's pushes stay
    /// dropped (typescript-language-server's, beside its tsserver pulls).
    #[default]
    LatestUnlessPulled,
}

/// How a server's diagnostics are pulled (§4.1, §7).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullDiagnostics {
    /// `textDocument/diagnostic`, when the server advertises
    /// `diagnosticProvider`.
    #[default]
    Advertised,
    /// tsserver's `syntacticDiagnosticsSync`, `semanticDiagnosticsSync` and
    /// `suggestionDiagnosticsSync`, sent back to back through
    /// `workspace/executeCommand` `typescript.tsserverRequest`, when the
    /// server registers that command (typescript-language-server). Its
    /// pushes merge tsserver's three kinds as they arrive, each of whatever
    /// text it was computed on, so no version fixes them. But tsserver runs
    /// no request queued after a `change` or `open` (its fence commands)
    /// before that one, so the three are computed on the text of the
    /// version sent before them. Checked by
    /// `tests::tsserver_diagnostics::pulls_through_tsserver_request` and
    /// recorded in docs/decisions/rq81bj4nvm-tsserver-diagnostics.md.
    TsserverRequest,
}

/// A running server's transport. Client → server bytes go to `input`.
pub struct ServerIo {
    pub input: Pin<Box<dyn AsyncWrite + Send>>,
    pub output: Pin<Box<dyn AsyncRead + Send>>,
    pub stderr: Option<Pin<Box<dyn AsyncRead + Send>>>,
    pub process: Box<dyn ServerProcess>,
}

/// How a server went away. Both fields are `None` when only its transport
/// is known to have closed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// The launcher's handle on what it started, for shutdown and crash
/// detection.
pub trait ServerProcess: Send {
    /// Resolves when the server has gone: exited, or its transport closed.
    /// Also after [`kill`](Self::kill), once it has taken effect: a
    /// replacement for the server waits for that.
    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>>;
    /// Forcibly stops it (kill the process group, close the proxy …).
    fn kill(&mut self);
    /// The id of the process it started on this machine, if it did and
    /// it's known: the memory report reads its memory by it. None by
    /// default, for a server behind a proxy or in a container.
    fn pid(&self) -> Option<u32> {
        None
    }
}

/// Hands fe-lsp a server's byte streams. A host implements it to sandbox,
/// containerise or proxy servers, or to refuse one: an `Err` marks the
/// server `Stopped` with the error's message.
pub trait ServerLauncher: Send + Sync {
    /// Called on the server's own thread; may block (e.g. start a
    /// container).
    ///
    /// `cancel` fires when the server is stopped, or its manager's
    /// [`KillSwitch`](crate::KillSwitch) is thrown, while it launches. A
    /// launch should then return promptly: with
    /// [`ErrorKind::Interrupted`](io::ErrorKind::Interrupted), or with what
    /// it has started, which fe-lsp kills before sending it anything.
    /// Either way the server is `Stopped(None)`, not failed. fe-lsp can't
    /// preempt a launch that ignores `cancel`, so a launcher that doesn't
    /// watch it must bound its own launch time.
    fn launch(&self, spec: &ServerSpec, root: &Path, cancel: &LaunchCancel)
    -> io::Result<ServerIo>;

    /// Whether `spec`'s command is there to launch at `root`, asked before
    /// each launch of a server that runs only if it is
    /// ([`ServerSpec::only_if_found`]). By default, whether
    /// [`LocalLauncher`] would find it: an absolute or relative command
    /// that is a file, or a bare one found in its Python environment's bin
    /// or on its `PATH`, as [`LoginPath::system`] has it. A launcher that
    /// runs servers elsewhere (a container) says where it would look.
    /// May block, as a launch may (the login shell).
    fn finds(&self, spec: &ServerSpec, root: &Path) -> bool {
        finds_local(spec, root, LoginPath::system())
    }
}

/// Asks a [`ServerLauncher::launch`] in progress to give up. fe-lsp makes
/// one per server instance and fires it on a stop or a kill; a host's tests
/// can make and fire their own. Clones share it, and once fired it stays
/// fired.
#[derive(Clone)]
pub struct LaunchCancel {
    own: Arc<Flag>,
    /// The manager's kill switch, which cancels it too.
    switch: Option<Arc<Flag>>,
}

impl LaunchCancel {
    pub fn new() -> Self {
        Self {
            own: Arc::default(),
            switch: None,
        }
    }

    /// One that `switch` fires too.
    pub(crate) fn linked(switch: Arc<Flag>) -> Self {
        Self {
            own: Arc::default(),
            switch: Some(switch),
        }
    }

    pub fn cancel(&self) {
        self.own.fire();
    }

    pub fn is_cancelled(&self) -> bool {
        self.own.fired() || self.switch.as_ref().is_some_and(|switch| switch.fired())
    }

    /// Resolves once it's cancelled, at once if it is already. A blocking
    /// launcher can wait on it beside its own work, with
    /// `async_io::block_on(futures::future::select(..))`.
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static {
        let own = Flag::wait(&self.own);
        let switch = self.switch.as_ref().map(Flag::wait);
        async move {
            match switch {
                None => own.await,
                Some(switch) => {
                    futures::future::select(pin!(own), pin!(switch)).await;
                }
            }
        }
    }
}

impl Default for LaunchCancel {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LaunchCancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchCancel")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// A one-way flag that can be waited on: [`LaunchCancel`]'s, and the
/// manager's kill switch.
pub(crate) struct Flag {
    fired: AtomicBool,
    /// Taken (dropped) when it fires, which resolves `receiver`.
    sender: Mutex<Option<oneshot::Sender<()>>>,
    receiver: Shared<oneshot::Receiver<()>>,
}

impl Default for Flag {
    fn default() -> Self {
        let (sender, receiver) = oneshot::channel();
        Self {
            fired: AtomicBool::new(false),
            sender: Mutex::new(Some(sender)),
            receiver: receiver.shared(),
        }
    }
}

impl Flag {
    pub(crate) fn fire(&self) {
        self.fired.store(true, Ordering::SeqCst);
        drop(
            self.sender
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
    }

    pub(crate) fn fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }

    /// Resolves once it has fired. It keeps the signal, so its sender can
    /// only go by firing.
    pub(crate) fn wait(this: &Arc<Self>) -> impl Future<Output = ()> + Send + 'static {
        let this = this.clone();
        async move {
            let _ = this.receiver.clone().await;
        }
    }
}

/// The default launcher: a local process tree (kiln-core's [`ProcessTree`]:
/// a process group on Unix, a job on Windows), with piped stdio, cwd = root
/// and the spec's environment. [`ServerProcess::kill`] kills the whole tree,
/// so the server's own children go too, as they do once the server exits or
/// its process is dropped.
///
/// A bare `command` (a name with no `/`) is looked up on the login shell's
/// `PATH` ([`LoginPath::system`]), which the process also gets, unless the
/// spec's `env` sets one: an app started from Finder has only a minimal
/// `PATH`, while servers are usually installed where a terminal finds
/// them. An absolute command is used as it is, and a relative one is under
/// the root (see [`LoginPath::resolve`]). A bare one not found on its
/// `PATH` fails to launch, as not found.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalLauncher;

impl LocalLauncher {
    /// A [`LocalLauncher`] looking bare commands up on `path` rather than
    /// on [`LoginPath::system`].
    pub fn with_login_path(path: Arc<LoginPath>) -> impl ServerLauncher {
        WithPath(path)
    }
}

impl ServerLauncher for LocalLauncher {
    fn launch(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        launch_local(spec, root, LoginPath::system(), cancel)
    }
}

struct WithPath(Arc<LoginPath>);

impl ServerLauncher for WithPath {
    fn launch(
        &self,
        spec: &ServerSpec,
        root: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        launch_local(spec, root, &self.0, cancel)
    }

    fn finds(&self, spec: &ServerSpec, root: &Path) -> bool {
        finds_local(spec, root, &self.0)
    }
}

/// Where [`launch_local`] looks for a spec's command, and what it finds.
struct Resolved {
    /// The spec's own `PATH`, from its `env`.
    spec_path: Option<OsString>,
    /// A Python server's environment, if it has one at the root.
    python: Option<python_env::PythonEnv>,
    /// Its bin, then the `PATH` the command is looked up on.
    env_path: Option<OsString>,
    /// What runs: `None` for a bare command not found.
    program: Option<PathBuf>,
}

/// Looks `spec`'s command up as [`launch_local`] runs it: in a Python
/// server's environment's bin first (python_env.rs), then on the spec's
/// `PATH`, or `login`'s.
fn resolve_local(spec: &ServerSpec, root: &Path, login: &LoginPath) -> Resolved {
    let spec_path = spec
        .env
        .iter()
        .rev()
        .find(|(name, _)| name == "PATH")
        .map(|(_, path)| OsString::from(path));
    let python = python_env::python_env(spec, root);
    let env_path = python.as_ref().and_then(|env| {
        let base = spec_path
            .clone()
            .or_else(|| login.path().map(OsStr::to_owned))
            .or_else(|| std::env::var_os("PATH"));
        prepend_path(&env.bin(), base.as_deref())
    });
    let program = login.resolve(
        &spec.command,
        env_path.as_deref().or(spec_path.as_deref()),
        root,
    );
    Resolved {
        spec_path,
        python,
        env_path,
        program,
    }
}

/// [`ServerLauncher::finds`] for a local launch looking bare commands up
/// on `login`'s `PATH`: whether [`launch_local`] would have a file to run.
pub(crate) fn finds_local(spec: &ServerSpec, root: &Path, login: &LoginPath) -> bool {
    resolve_local(spec, root, login)
        .program
        .is_some_and(|program| program.is_file())
}

/// Resolves the command (which may run the login shell, within
/// [`LOGIN_SHELL_TIMEOUT`]), then spawns it, unless `cancel` fired
/// meanwhile.
fn launch_local(
    spec: &ServerSpec,
    root: &Path,
    login: &LoginPath,
    cancel: &LaunchCancel,
) -> io::Result<ServerIo> {
    // A Python server's environment's bin goes first, to look the command
    // up on and on the server's PATH (python_env.rs).
    let Resolved {
        spec_path,
        python,
        env_path,
        program,
    } = resolve_local(spec, root, login);
    let program = program.ok_or_else(|| {
        python_env::not_found(spec, root, python.as_ref()).unwrap_or_else(|| {
            let why = tr!(
                "lsp-server-not-found",
                name = spec.command.display().to_string()
            );
            io::Error::new(io::ErrorKind::NotFound, why.to_string())
        })
    })?;
    let mut command = std::process::Command::new(program);
    // Also for absolute commands: a server may run other programs off
    // its PATH (`#!/usr/bin/env node`).
    if spec_path.is_none()
        && let Some(path) = login.path()
    {
        command.env("PATH", path);
    }
    command
        .args(&spec.args)
        .current_dir(root)
        .envs(spec.env.iter().map(|(k, v)| (k, v)));
    // Over the spec's own, as an activated environment's shell has them.
    if let (Some(env), Some(path)) = (&python, &env_path) {
        command.env("PATH", path).env("VIRTUAL_ENV", env.dir());
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if cancel.is_cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            tr!("lsp-launch-cancelled", name = spec.name.as_str()).to_string(),
        ));
    }
    // The server and what it starts are one tree, killed together: on
    // Windows it is in its job before it runs, and it has no console window.
    let mut tree = ProcessTree::spawn(&mut command)?;
    let (Some(input), Some(output), stderr) =
        (tree.take_stdin(), tree.take_stdout(), tree.take_stderr())
    else {
        return Err(io::Error::other(tr!("lsp-launch-stdio").to_string()));
    };
    let input = asynchronous(input)?;
    let output = asynchronous(output)?;
    let stderr = stderr.map(asynchronous).transpose()?;
    let process = LocalProcess::new(tree, &spec.name)?;
    Ok(ServerIo {
        input: Box::pin(input),
        output: Box::pin(output),
        stderr: stderr.map(|s| Box::pin(s) as Pin<Box<dyn AsyncRead + Send>>),
        process: Box::new(process),
    })
}

/// One of the server's pipes, as async-process makes it: registered with
/// async-io's reactor on Unix, on a thread pool on Windows, where a pipe
/// can't be.
#[cfg(unix)]
fn asynchronous<T: std::os::fd::AsFd>(pipe: T) -> io::Result<async_io::Async<T>> {
    async_io::Async::new(pipe)
}

#[cfg(windows)]
fn asynchronous<T>(pipe: T) -> io::Result<blocking::Unblock<T>> {
    Ok(blocking::Unblock::new(pipe))
}

/// `dir`, then `path`'s entries, as a `PATH`; `None` (with a warning) if
/// `dir` can't go in one, holding the list separator.
fn prepend_path(dir: &Path, path: Option<&OsStr>) -> Option<OsString> {
    let entries =
        std::iter::once(dir.to_owned()).chain(path.into_iter().flat_map(std::env::split_paths));
    std::env::join_paths(entries)
        .inspect_err(|err| {
            log::warn!(
                "the Python environment's {} can't go on a PATH, so it isn't searched: {err}",
                dir.display()
            );
        })
        .ok()
}

/// The home directory, `$HOME` (`%USERPROFILE%` on Windows, where `HOME`
/// is seldom set), if it's absolute: what a leading `~` stands for.
pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                None
            }
        })
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
}

/// How long the login shell may take to print its `PATH`.
pub const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(2);

/// What the login shell runs: `printf %s "$PATH"`, with a line break after
/// it, appended to the file [`PATH_FILE_VAR`] names.
#[cfg(unix)]
const PRINT_PATH: &str = r#"printf "%s\n" "$PATH" >> "$FASTEDIT_LOGIN_PATH_FILE""#;

/// Names the file the login shell writes its `PATH` to.
#[cfg(unix)]
const PATH_FILE_VAR: &str = "FASTEDIT_LOGIN_PATH_FILE";

/// The `PATH` a login shell has, which bare commands are looked up on
/// (docs/decisions/lsp-client.md §3.3). The shell runs once, the first
/// time its `PATH` is needed, as `<shell> -l -c 'printf "%s\n" "$PATH" >>
/// "$FASTEDIT_LOGIN_PATH_FILE"'`, and what it wrote is kept.
///
/// The `PATH` goes to a file of Tenmoku's, not the shell's output, where
/// a profile's or logout script's chatter could pass for it. Only that
/// command writes there, and its final line break shows it wrote the
/// whole `PATH`, so any `PATH` is kept as it was written: relative
/// entries, or an empty one, which a shell takes as its working
/// directory. If there's nowhere to put that file, or the shell fails,
/// takes more than [`LOGIN_SHELL_TIMEOUT`], or ends without having written
/// its `PATH`, this process's `PATH` is used instead, and why is logged.
pub struct LoginPath {
    shell: PathBuf,
    /// What a leading `~` stands for.
    home: Option<PathBuf>,
    path: OnceLock<Option<OsString>>,
}

impl LoginPath {
    /// The `PATH` the login shell `shell` prints, with `$HOME` as `~`
    /// (`%USERPROFILE%` on Windows, where `HOME` is seldom set).
    pub fn new(shell: impl Into<PathBuf>) -> Self {
        Self::with_home(shell, home_dir())
    }

    /// As [`new`](Self::new), with `home` as `~`, or no `~` at all.
    pub(crate) fn with_home(shell: impl Into<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            shell: shell.into(),
            home,
            path: OnceLock::new(),
        }
    }

    /// `$SHELL`'s, or, if that isn't an absolute path, `/bin/sh`'s, which
    /// is logged; shared by every [`LocalLauncher`].
    pub fn system() -> &'static LoginPath {
        static SYSTEM: LazyLock<LoginPath> = LazyLock::new(|| {
            // Windows has no login shell: commands are looked up on
            // Tenmoku's own PATH, which a user's environment sets.
            if cfg!(windows) {
                return LoginPath::new(PathBuf::new());
            }
            let shell = std::env::var_os("SHELL").filter(|shell| Path::new(shell).is_absolute());
            LoginPath::new(shell.unwrap_or_else(|| {
                log::warn!(
                    "SHELL isn't an absolute path, so language servers are looked up on the \
                     PATH of /bin/sh as a login shell"
                );
                "/bin/sh".into()
            }))
        });
        &SYSTEM
    }

    /// The login shell's `PATH`: on Windows, which has none, `None`.
    #[cfg(windows)]
    pub fn path(&self) -> Option<&OsStr> {
        let _ = (&self.shell, &self.path);
        None
    }

    /// The login shell's `PATH`, running it the first time; `None` if it
    /// failed.
    #[cfg(unix)]
    pub fn path(&self) -> Option<&OsStr> {
        self.path
            .get_or_init(|| match run_login_shell(&self.shell) {
                Ok(path) => Some(path),
                Err(why) => {
                    log::warn!(
                        "bare language server commands are looked up on Tenmoku's own PATH: \
                         the login shell {} {why}",
                        self.shell.display()
                    );
                    None
                }
            })
            .as_deref()
    }

    /// The program a [`LocalLauncher`] looking bare commands up on this
    /// path runs for `spec` at `root`: a Python server's looked for in its
    /// environment's bin first (python_env.rs), then as
    /// [`resolve`](Self::resolve) has it. `None` for a bare command not
    /// found. A host that checks what a launch would run asks this. May
    /// block, as a launch may.
    pub fn program(&self, spec: &ServerSpec, root: &Path) -> Option<PathBuf> {
        resolve_local(spec, root, self).program
    }

    /// What to run for `command`, started in `cwd`, as a shell started
    /// there would run it. A bare name (no `/`) is the first file this
    /// process may run on one `PATH`, in order: `spec_path` if given, else
    /// the login shell's, or this process's if the shell failed. An
    /// absolute command is used as it is, and a relative one is under
    /// `cwd`.
    ///
    /// In a command and in a `PATH` entry alike, a leading `~` (alone or
    /// before a `/`) is the home directory, as bash has it, and never a
    /// directory named `~` under `cwd`. Other relative or empty entries are
    /// skipped, because `cwd` is the workspace root, which may be untrusted:
    /// a `PATH` holding `.`, a trailing `:` or `node_modules/.bin` must not
    /// run a server a cloned repository ships there as soon as a file opens.
    /// A relative `command` (with a `/`) is still under `cwd`, as whoever
    /// wrote it meant. `None` for a bare name not found, or a `~` with no
    /// home.
    pub fn resolve(
        &self,
        command: &Path,
        spec_path: Option<&OsStr>,
        cwd: &Path,
    ) -> Option<PathBuf> {
        if !is_bare(command) {
            let joined = cwd.join(expand_home(command, self.home.as_deref())?);
            // On Windows `\tools\x.exe` is on the current drive, as a launch
            // would find it.
            if cfg!(windows) && joined.has_root() && !joined.is_absolute() {
                return std::path::absolute(&joined).ok();
            }
            return Some(joined);
        }
        let process_path;
        let path = match spec_path.or_else(|| self.path()) {
            Some(path) => path,
            None => {
                process_path = std::env::var_os("PATH")?;
                &process_path
            }
        };
        find_executable(command, path, self.home.as_deref())
    }
}

/// A name with no `/`, such as `rust-analyzer`: one looked up on a `PATH`,
/// as `execvp` would.
pub(crate) fn is_bare(command: &Path) -> bool {
    !command
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .any(|&byte| std::path::is_separator(char::from(byte)))
        && !command.has_root()
}

/// `path` with a leading `~`, alone or before a `/`, made `home`; `None`
/// with no home. Anything else (`~user` too) as it is.
fn expand_home(path: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let mut components = path.components();
    match components.next() {
        Some(Component::Normal(first)) if first == "~" => Some(home?.join(components.as_path())),
        _ => Some(path.to_owned()),
    }
}

/// The first `dir/name` on `path` that is a file this process may run,
/// a `dir` with a leading `~` being under `home`. Only absolute
/// directories are searched: empty, `.` and other relative entries are
/// skipped, because they'd resolve under `cwd`, which is the workspace and
/// may be untrusted (a cloned repository could ship a `rust-analyzer` there
/// for a `PATH` holding `.`, an empty entry or `node_modules/.bin`). As in
/// a shell's lookup, a file it may not run is passed over for the next.
fn find_executable(name: &Path, path: &OsStr, home: Option<&Path>) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter_map(|dir| {
            // A `~` entry with no home is nowhere.
            let dir = expand_home(&dir, home)?;
            dir.is_absolute().then_some(dir)
        })
        .flat_map(|dir| candidates(&dir, name))
        .find(|candidate| is_runnable(candidate))
}

/// What `name` may be in `dir`: `dir/name`.
#[cfg(unix)]
fn candidates(dir: &Path, name: &Path) -> Vec<PathBuf> {
    vec![dir.join(name)]
}

/// What `name` may be in `dir`: `dir\name`, then with each of `PATHEXT`'s
/// extensions (`.exe`, `.cmd`, …), as `cmd` looks a command up.
#[cfg(windows)]
fn candidates(dir: &Path, name: &Path) -> Vec<PathBuf> {
    let mut candidates = vec![dir.join(name)];
    for extension in program_extensions() {
        let mut with = dir.join(name).into_os_string();
        with.push(&extension);
        candidates.push(PathBuf::from(with));
    }
    candidates
}

/// `PATHEXT`'s extensions, each with its dot and in lower case as files
/// are usually named (`.exe`, not `.EXE`), or Windows' default.
#[cfg(windows)]
fn program_extensions() -> Vec<String> {
    std::env::var("PATHEXT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned())
        .split(';')
        .map(str::trim)
        .filter(|ext| ext.starts_with('.') && ext.len() > 1)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// A file the kernel lets this process execute, judged for its effective
/// user and groups as `exec` judges it: an execute bit alone may be
/// another user's, and an ACL may deny it. (rustix's `fs` is on through
/// async-io.)
#[cfg(unix)]
fn is_runnable(file: &Path) -> bool {
    use rustix::fs::{Access, AtFlags, CWD};
    std::fs::metadata(file).is_ok_and(|meta| meta.is_file())
        && rustix::fs::accessat(CWD, file, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
}

/// A file Windows runs as a program: one whose extension is `PATHEXT`'s.
#[cfg(windows)]
fn is_runnable(file: &Path) -> bool {
    let Some(extension) = file.extension().and_then(OsStr::to_str) else {
        return false;
    };
    std::fs::metadata(file).is_ok_and(|meta| meta.is_file())
        && program_extensions()
            .iter()
            .any(|known| known[1..].eq_ignore_ascii_case(extension))
}

/// Runs `shell -l -c` [`PRINT_PATH`] in a process group of its own and
/// returns the `PATH` it wrote, or why not, within [`LOGIN_SHELL_TIMEOUT`].
/// It runs on a thread of its own, so nothing the shell does (an exec or a
/// reap stuck on a hung file system, say) holds this up past the deadline;
/// that thread kills the shell's group then, and is left to finish alone.
#[cfg(unix)]
fn run_login_shell(shell: &Path) -> Result<OsString, String> {
    let deadline = Instant::now() + LOGIN_SHELL_TIMEOUT;
    let (sender, written) = std::sync::mpsc::channel();
    let shell = shell.to_owned();
    std::thread::Builder::new()
        .name("fe-lsp login shell".into())
        .spawn(move || {
            let _ = sender.send(capture_login_path(&shell, deadline));
        })
        .map_err(|err| format!("couldn't be run: {err}"))?;
    match written.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(written) => written,
        Err(RecvTimeoutError::Timeout) => Err(too_slow()),
        Err(RecvTimeoutError::Disconnected) => Err("stopped without an answer".into()),
    }
}

#[cfg(unix)]
fn too_slow() -> String {
    format!(
        "took over {} s to print its PATH",
        LOGIN_SHELL_TIMEOUT.as_secs()
    )
}

/// [`run_login_shell`]'s work, given until `deadline`: the `PATH` the
/// shell wrote, what's in its file before the final line break. The group
/// is killed if the shell takes longer. What it prints itself is
/// discarded.
#[cfg(unix)]
fn capture_login_path(shell: &Path, deadline: Instant) -> Result<OsString, String> {
    let file = PathFile::create().map_err(|err| format!("had nowhere to write its PATH: {err}"))?;
    let mut command = std::process::Command::new(shell);
    command
        .args(["-l", "-c", PRINT_PATH])
        .env(PATH_FILE_VAR, &file.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut tree =
        ProcessTree::spawn(&mut command).map_err(|err| format!("didn't start: {err}"))?;
    // Returning drops the tree, which kills the shell's group and reaps it.
    let status = loop {
        match tree.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) => return Err(too_slow()),
            Err(err) => return Err(format!("couldn't be waited for: {err}")),
        }
    };
    drop(tree);
    if !status.success() {
        return Err(format!("failed: {status}"));
    }
    let written = std::fs::read(&file.0)
        .map_err(|err| format!("wrote a PATH that couldn't be read back: {err}"))?;
    // Nothing, or no line break: the command didn't run, or didn't finish.
    match written.strip_suffix(b"\n") {
        Some(path) => Ok(OsStr::from_bytes(path).to_owned()),
        None => Err("ended without writing its PATH".into()),
    }
}

/// An empty file, new and only this user's, for the login shell to append
/// its `PATH` to. Removed when dropped.
#[cfg(unix)]
struct PathFile(PathBuf);

#[cfg(unix)]
impl PathFile {
    /// In the temporary directory, or in `/tmp` if that one can't be used.
    fn create() -> io::Result<Self> {
        let mut failed = None;
        for dir in [std::env::temp_dir(), PathBuf::from("/tmp")] {
            // Absolute, in case the shell's profile changes directory. An
            // empty `TMPDIR` can't be.
            let created = std::path::absolute(dir).and_then(|dir| Self::create_in(&dir));
            match created {
                Ok(file) => return Ok(file),
                Err(err) => {
                    failed.get_or_insert(err);
                }
            }
        }
        Err(failed.expect("tried at least once"))
    }

    fn create_in(dir: &Path) -> io::Result<Self> {
        let mut taken = None;
        for attempt in 0..16_u32 {
            // Random, so that no one can take every name first.
            let random = RandomState::new().hash_one(attempt);
            let path = dir.join(format!(
                "fastedit-login-path-{}-{random:016x}",
                std::process::id()
            ));
            // Never an existing file, or what a link there points to.
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(_) => return Ok(Self(path)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => taken = Some(err),
                Err(err) => return Err(err),
            }
        }
        Err(taken.expect("tried at least once"))
    }
}

#[cfg(unix)]
impl Drop for PathFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A language server's [`ProcessTree`], owned by a thread of its own, which
/// kills the whole tree - the server itself, not only its process group -
/// and reaps it.
///
/// On Unix that thread is asked for the kill rather than signalled, because
/// `SIGKILL` to the group reaches nothing of a server that has left it, and
/// only the tree's owner can reach the server itself ([`ProcessTree::kill`]
/// falls back to the direct child). On Windows a tree is a job, which its
/// [`TreeHandle`](kiln_core::platform::TreeHandle) terminates from anywhere.
struct LocalProcess {
    /// Unix: the kill, asked of the thread that owns the tree.
    #[cfg(unix)]
    ask: std::sync::mpsc::Sender<TreeRequest>,
    /// Windows: the tree's job, terminated from here.
    #[cfg(windows)]
    tree: TreeHandle,
    id: u32,
    /// The server's exit, sent once it is reaped.
    reaped: oneshot::Receiver<ExitInfo>,
    exit: Option<ExitInfo>,
}

/// What the thread that owns a server's tree waits to be told on Unix,
/// where it can't both wait for the server and watch for a kill.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
enum TreeRequest {
    /// The server has exited; the tree is waited for, which kills what it
    /// left running and reaps it.
    Exited,
    /// The tree is to be killed now, without waiting for an exit that may
    /// never come.
    Kill,
}

impl LocalProcess {
    /// Starts the threads that own `tree` and, on Unix, watch for its
    /// server's exit. A thread that can't start fails the launch, and the
    /// tree, dropped, is killed.
    fn new(tree: ProcessTree, name: &str) -> io::Result<Self> {
        let id = tree.id();
        let (sender, reaped) = oneshot::channel();
        let name = name.to_owned();
        #[cfg(windows)]
        let handle = tree.handle();
        #[cfg(unix)]
        let (ask, asked) = std::sync::mpsc::channel();
        // Started before the tree is handed over: a watcher that can't
        // start fails the launch while the tree is still here to be killed.
        #[cfg(unix)]
        watch_for_exit(id, ask.clone())?;
        std::thread::Builder::new()
            .name(kiln_l10n::verbatim!("fe-lsp server wait").into())
            .spawn(move || {
                let mut tree = tree;
                // Both end the whole tree and reap the server: `wait` once
                // it has exited by itself, `kill` for a cancellation, which
                // must not wait for an exit first.
                #[cfg(unix)]
                let waited = match asked.recv() {
                    Ok(TreeRequest::Exited) => tree.wait(),
                    // Killed, or nothing is left to ask: either way nothing
                    // waits for this server to exit by itself any more.
                    Ok(TreeRequest::Kill) | Err(_) => tree.kill(),
                };
                #[cfg(windows)]
                let waited = tree.wait();
                let exit = exit_of(waited, &name, id);
                // Killed and reaped before the exit is told, also when
                // the wait failed.
                drop(tree);
                let _ = sender.send(exit);
            })?;
        Ok(Self {
            #[cfg(unix)]
            ask,
            #[cfg(windows)]
            tree: handle,
            id,
            reaped,
            exit: None,
        })
    }
}

/// `waited`'s exit, or nothing known once a wait has failed, which is
/// logged against the server's `name` and `id`.
fn exit_of(waited: io::Result<std::process::ExitStatus>, name: &str, id: u32) -> ExitInfo {
    match waited {
        Ok(status) => ExitInfo {
            code: status.code(),
            #[cfg(unix)]
            signal: status.signal(),
            #[cfg(windows)]
            signal: None,
        },
        Err(err) => {
            log::warn!("waiting for language server {name} ({id}): {err}");
            ExitInfo::default()
        }
    }
}

/// Starts a thread that waits for the server `id` to exit and tells the
/// thread that owns its tree, which is waiting to be told. The exit is left
/// for the tree to reap, so the group's id stays the server's meanwhile.
///
/// Only an exit that was seen is told: after any other end of the wait the
/// tree is killed by a cancellation or by its drop, never waited for.
#[cfg(unix)]
fn watch_for_exit(id: u32, ask: std::sync::mpsc::Sender<TreeRequest>) -> io::Result<()> {
    use rustix::process::{Pid, WaitId, WaitIdOptions};

    let pid = i32::try_from(id)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    std::thread::Builder::new()
        .name(kiln_l10n::verbatim!("fe-lsp server exit").into())
        .spawn(move || {
            loop {
                // `NOWAIT` leaves the exit to be reaped, which the tree
                // owns, as kiln-core's own wait does.
                match rustix::process::waitid(
                    WaitId::Pid(pid),
                    WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
                ) {
                    Ok(_) => {
                        let _ = ask.send(TreeRequest::Exited);
                        return;
                    }
                    Err(rustix::io::Errno::INTR) => continue,
                    // Reaped already, by a kill: the tree's owner is done.
                    Err(err) => {
                        log::debug!("watching language server {id} for its exit: {err}");
                        return;
                    }
                }
            }
        })?;
    Ok(())
}

/// A process dropped without having been seen to exit (its thread
/// panicked, say) takes its tree with it.
impl Drop for LocalProcess {
    fn drop(&mut self) {
        if self.exit.is_none() {
            self.kill();
            // Reaped before the thread ends, which a replacement waits for.
            let _ = async_io::block_on(&mut self.reaped);
        }
    }
}

impl ServerProcess for LocalProcess {
    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        Box::pin(async move {
            if let Some(exit) = self.exit {
                return exit;
            }
            // A waiting thread that went without telling: nothing is known.
            let exit = (&mut self.reaped).await.unwrap_or_default();
            self.exit = Some(exit);
            exit
        })
    }

    /// The whole tree at once. On Unix the thread that owns the tree is
    /// asked to kill it, because a server that has left its process group
    /// isn't reached by a signal to that group and only the tree's owner
    /// can reach the server itself; on Windows the tree's job is
    /// terminated from here. Nothing, once the server is reaped: its
    /// waiting thread has killed what was left by then.
    fn kill(&mut self) {
        #[cfg(unix)]
        {
            // Gone once its thread has ended, which it does having killed
            // and reaped the tree.
            let _ = self.ask.send(TreeRequest::Kill);
        }
        #[cfg(windows)]
        self.tree.kill();
    }

    /// Until it's seen to exit, when the id may go to another process.
    fn pid(&self) -> Option<u32> {
        self.exit.is_none().then_some(self.id)
    }
}
