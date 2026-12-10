//! Connecting (design § 2.2, § 2.4, § 3; D § 2.5, § 4): ssh, the
//! bootstrap's probe, the upload when the host lacks this build's server,
//! and the handshake, with a [`State`] for each step and the error table's
//! messages when one fails.
//!
//! A refused handshake (by either side) on a release install reinstalls
//! once: the server there is another build, say a stale install. A second
//! refusal is an error. A `remote.dev_server` is never reinstalled, as its
//! folder is named for its contents: reinstalling uploads the same binary.
//!
//! A reconnect ([`Connector::connect_resuming`]) is the same connect, bootstrap
//! and reinstall included, with `Hello.resume` naming the session to re-attach
//! to (D § 7).

use crate::bootstrap::{self, Asset, Line, Probe};
use crate::source::{DevServer, Payload, ServerSource};
use crate::transport::{Cut, Link, RemoteTransport};
use fe_git::askpass::Withdrawn;
use fe_git::{Askpass, AskpassRequest};
use fe_remote_proto::{Config, HandshakeError, Location, Mux, OPEN_REQUESTS, Resume, Welcome};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// How much of the archive goes in one write, and so how often
/// [`State::Uploading`] reports.
const UPLOAD_CHUNK: usize = 64 * 1024;

/// The longest line read from the bootstrap, and the most of a stderr line
/// the log keeps.
const MAX_LINE: usize = 4096;

/// How many lines before the probe are let pass: a login shell's greeting.
const MAX_GREETING: usize = 256;

/// The lines the connection log keeps.
const LOG_LINES: usize = 2000;

/// How long a failed ssh's stderr is waited on to end, once ssh has exited:
/// a `ProxyCommand` left running may hold it open.
const STDERR_WAIT: Duration = Duration::from_secs(2);

/// How often a wait on the child, or on its stderr, looks to see whether
/// it's over.
const EXIT_POLL: Duration = Duration::from_millis(20);

/// Where a connect is, as the connect dialog's status line shows it
/// (design § 2.2). Downloading and verifying a release archive come before
/// the upload, from the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// ssh is starting: "Connecting to neon…".
    Connecting,
    /// An askpass prompt is up: "Waiting for you to sign in to neon". The
    /// next state ends it.
    SigningIn {
        prompt: String,
    },
    /// The bootstrap's first line: "Checking neon…".
    Probing(Probe),
    /// The archive is going up: "Installing on neon… 60%".
    Uploading {
        sent: u64,
        total: u64,
    },
    /// The handshake was refused, so the server is reinstalled once:
    /// "tenmoku-server on neon is a different build (0.2.9+ab12cd3).
    /// Reinstalling…". `theirs` is the server's build, or the refusal's
    /// reason when it names none.
    Reinstalling {
        theirs: String,
    },
    /// The server is starting, until the handshake's `Welcome`: "Starting
    /// tenmoku-server…".
    Starting,
    Connected,
}

/// Why a connect failed (design § 2.4).
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Couldn't start {what}: {error}")]
    Spawn { what: String, error: io::Error },
    /// ssh failed: its last stderr line.
    #[error("Couldn't connect to {host}: {line}")]
    Ssh { host: String, line: String },
    #[error("{host} didn't accept the sign-in.")]
    SignIn { host: String },
    #[error(
        "The host key for {host} has changed. This could mean someone is intercepting the \
         connection. Tenmoku won't connect until the key in ~/.ssh/known_hosts is fixed."
    )]
    HostKeyChanged { host: String },
    #[error("tenmoku-server isn't built for {os} {arch}.")]
    Unsupported { os: String, arch: String },
    #[error(
        "This development build has no matching tenmoku-server release. Set \
         remote.dev_server to a server built for {asset}."
    )]
    NoRelease { asset: Asset },
    #[error("Couldn't read the tenmoku-server archive for {asset}: {error}")]
    Archive { asset: Asset, error: io::Error },
    #[error("Couldn't read remote.dev_server {}: {error}", path.display())]
    DevServer { path: PathBuf, error: io::Error },
    #[error("{build:?} can't name a tenmoku-server install")]
    Build { build: String },
    #[error("The bootstrap on {host} printed {line:?}")]
    Bootstrap { host: String, line: String },
    #[error("Couldn't install on {host}: {message}")]
    Install { host: String, message: String },
    /// D § 4's message: a dev server is never reinstalled.
    #[error(
        "remote.dev_server is build {theirs}, this client is {ours}. Build it from the same checkout."
    )]
    DevServerBuild { theirs: String, ours: String },
    /// The handshake was refused again after the reinstall.
    #[error("tenmoku-server on {host} is still a different build ({theirs}) after reinstalling.")]
    StillRefused { host: String, theirs: String },
    #[error("Couldn't start tenmoku-server on {host}: {error}")]
    Handshake { host: String, error: HandshakeError },
    /// The connect's [`Cancel`] was cancelled.
    #[error("Cancelled the connect to {host}.")]
    Cancelled { host: String },
}

/// Stops a connect in progress ([`Connector::connect_until`]): ssh is
/// killed, a sign-in prompt waiting is withdrawn, and the server's download
/// ([`crate::Download::release_until`]) or upload stops. Clones share it,
/// and once cancelled it stays cancelled.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<Cancelling>>);

#[derive(Default)]
struct Cancelling {
    cancelled: bool,
    /// What runs once it's cancelled, by [`OnCancel`]'s id.
    hooks: Vec<(u64, Box<dyn FnOnce() + Send>)>,
    next: u64,
}

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    /// Cancels, running what waits on it on this thread: nothing that
    /// blocks.
    pub fn cancel(&self) {
        let hooks = {
            let mut state = self.lock();
            if state.cancelled {
                return;
            }
            state.cancelled = true;
            std::mem::take(&mut state.hooks)
        };
        for (_, hook) in hooks {
            hook();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.lock().cancelled
    }

    /// Resolves once it's cancelled, at once if it is already.
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static {
        let (sender, receiver) = futures::channel::oneshot::channel();
        let hook = self.on_cancel(move || {
            let _ = sender.send(());
        });
        async move {
            let _hook = hook;
            let _ = receiver.await;
        }
    }

    /// Runs `then` once it's cancelled, at once if it is already; never
    /// once the returned guard has dropped.
    pub(crate) fn on_cancel(&self, then: impl FnOnce() + Send + 'static) -> OnCancel {
        let mut state = self.lock();
        if state.cancelled {
            drop(state);
            then();
            return OnCancel {
                cancel: self.clone(),
                id: None,
            };
        }
        let id = state.next;
        state.next += 1;
        state.hooks.push((id, Box::new(then)));
        OnCancel {
            cancel: self.clone(),
            id: Some(id),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cancelling> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Cancel").field(&self.is_cancelled()).finish()
    }
}

/// [`Cancel::on_cancel`]'s hook, which goes as this drops.
pub(crate) struct OnCancel {
    cancel: Cancel,
    /// `None` once it has run.
    id: Option<u64>,
}

impl OnCancel {
    /// Unregisters the hook: true if that was before the cancel, so it
    /// never runs; false if it has run, or is running, with the cancel.
    pub(crate) fn disarm(mut self) -> bool {
        let Some(id) = self.id.take() else {
            return false;
        };
        let mut state = self.cancel.lock();
        let armed = state.hooks.iter().any(|(hook, _)| *hook == id);
        state.hooks.retain(|(hook, _)| *hook != id);
        armed
    }
}

impl Drop for OnCancel {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.cancel.lock().hooks.retain(|(hook, _)| *hook != id);
        }
    }
}

/// A failed connect: why, and the connection log for Show Log.
#[derive(Debug)]
pub struct Failed {
    pub error: ConnectError,
    pub log: String,
}

/// The answer function a sign-in prompt is put to, as `Askpass::new` takes
/// it.
pub type Answer = Arc<dyn Fn(&AskpassRequest, &Withdrawn) -> Option<String> + Send + Sync>;

/// How ssh's prompts reach the user: `Askpass::new`'s arguments.
#[derive(Clone)]
pub struct SignIn {
    /// The askpass helper and its arguments, such as `tenmoku --askpass`.
    pub helper: Vec<OsString>,
    /// Where each connect's private askpass folder is made.
    pub dir: PathBuf,
    pub answer: Answer,
}

/// What a connect needs.
pub struct Connector {
    pub transport: Arc<dyn RemoteTransport>,
    /// The host as messages name it: `neon`.
    pub host: String,
    pub location: Location,
    pub source: ServerSource,
    /// The handshake's protocol, build and window, and the heartbeat. The
    /// build also names the install.
    pub mux: fe_remote_proto::Config,
    pub sign_in: SignIn,
}

/// A connected link to the host's server.
pub struct Connection {
    mux: Mux,
    welcome: Welcome,
    resumed: bool,
    log: Log,
    /// The transport's, such as ssh's askpass session: after the mux, so
    /// it outlives the link. In a mutex only so a connection can be shared
    /// between threads.
    _keep: Mutex<Option<Box<dyn Send>>>,
}

impl Connection {
    /// A connection over a link made another way than [`Connector::connect`]:
    /// an in-process server's, say. Its log is empty.
    pub fn over(mux: Mux, welcome: Welcome) -> Connection {
        Connection {
            mux,
            welcome,
            resumed: false,
            log: Log::default(),
            _keep: Mutex::new(None),
        }
    }

    pub fn mux(&self) -> &Mux {
        &self.mux
    }

    pub fn welcome(&self) -> &Welcome {
        &self.welcome
    }

    /// Whether the server re-attached to the session the connect asked to
    /// resume. False for a connect that asked for none, and when the server
    /// had no such session waiting and made a fresh one, whose streams and
    /// watches know nothing of the old one's.
    pub fn resumed(&self) -> bool {
        self.resumed
    }

    /// The connection log: ssh's stderr, which keeps coming, and the
    /// bootstrap's transcript.
    pub fn log(&self) -> String {
        self.log.text()
    }

    /// Hangs up through a shared reference: a clone of the `Arc` held by a
    /// watch, a forward or a call in flight no longer keeps the link up.
    /// Those end with a lost link.
    pub fn shutdown(&self) {
        self.mux.hang_up();
    }

    /// Hangs up.
    pub fn close(self) {
        self.mux.close();
    }
}

/// ssh's stderr and the bootstrap's transcript, as Show Log shows them.
///
/// A handle on one connect's log, shared with its [`Connect`], its
/// [`Connection`] and, through [`Connector::connect_logged`], whoever made
/// it: it reads while the connect is still running.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<LogLines>>);

#[derive(Default)]
struct LogLines {
    all: VecDeque<String>,
    /// stderr's alone, to tell why ssh failed.
    stderr: VecDeque<String>,
    /// Its last line is written: what comes after isn't kept.
    ended: bool,
    /// Called, from the writing thread, after each line is kept.
    watchers: Vec<Arc<dyn Fn() + Send + Sync>>,
}

impl LogLines {
    fn push(&mut self, line: String, stderr: bool) {
        if self.ended {
            return;
        }
        let keep = |lines: &mut VecDeque<String>, line: String| {
            if lines.len() == LOG_LINES {
                lines.pop_front();
            }
            lines.push_back(line);
        };
        if stderr {
            keep(&mut self.stderr, line.clone());
        }
        keep(&mut self.all, line);
    }
}

impl Log {
    fn lock(&self) -> std::sync::MutexGuard<'_, LogLines> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn push(&self, line: String, stderr: bool) {
        let watchers = {
            let mut lines = self.lock();
            if lines.ended {
                return;
            }
            lines.push(line, stderr);
            lines.watchers.clone()
        };
        for watch in watchers {
            watch();
        }
    }

    /// Calls `watch` after each line is written, from the thread writing
    /// it, so it must not block.
    pub fn watch(&self, watch: impl Fn() + Send + Sync + 'static) {
        self.lock().watchers.push(Arc::new(watch));
    }

    /// Writes `line` as a bootstrap transcript line does, for a connect
    /// that isn't ssh's: a test's.
    #[doc(hidden)]
    pub fn note(&self, line: impl Into<String>) {
        self.boot(line);
    }

    /// A line of the bootstrap's transcript.
    fn boot(&self, line: impl Into<String>) {
        self.push(format!("bootstrap: {}", line.into()), false);
    }

    /// Writes its last line, `line`, unless that's written.
    fn end(&self, line: &str) {
        let watchers = {
            let mut lines = self.lock();
            let was = lines.ended;
            lines.push(line.to_owned(), false);
            lines.ended = true;
            if was {
                Vec::new()
            } else {
                lines.watchers.clone()
            }
        };
        for watch in watchers {
            watch();
        }
    }

    /// Everything logged so far, a line each.
    pub fn text(&self) -> String {
        let lines = self.lock();
        let mut text = String::new();
        for line in &lines.all {
            text.push_str(line);
            text.push('\n');
        }
        text
    }

    fn stderr(&self) -> Vec<String> {
        self.lock().stderr.iter().cloned().collect()
    }
}

/// What gets installed: the folder, and the payload when it's known before
/// the probe (a dev server's).
struct Target {
    dir: String,
    payload: Option<Payload>,
}

type States = Arc<dyn Fn(&State) + Send + Sync>;

impl Connector {
    /// Connects, reporting each [`State`] to `on_state` as it's reached,
    /// from this thread or, for [`State::SigningIn`], the askpass's.
    /// Blocks until connected or failed.
    pub fn connect(
        &self,
        on_state: impl Fn(&State) + Send + Sync + 'static,
    ) -> Result<Connection, Failed> {
        self.connect_until(&Cancel::new(), on_state)
    }

    /// [`Connector::connect`], until `cancel` is cancelled: then it fails
    /// soon after with [`ConnectError::Cancelled`], ssh killed and reaped
    /// and its sign-in prompt withdrawn, its log ending `cancelled` after
    /// what was logged until then. A connection made as it's cancelled is
    /// closed.
    pub fn connect_until(
        &self,
        cancel: &Cancel,
        on_state: impl Fn(&State) + Send + Sync + 'static,
    ) -> Result<Connection, Failed> {
        self.connect_logged(cancel, Log::default(), on_state)
    }

    /// [`Connector::connect_until`], writing the connect's log to `log`,
    /// which the caller keeps a handle on and can read while this blocks.
    pub fn connect_logged(
        &self,
        cancel: &Cancel,
        log: Log,
        on_state: impl Fn(&State) + Send + Sync + 'static,
    ) -> Result<Connection, Failed> {
        self.connect_resuming(None, cancel, log, on_state)
    }

    /// [`Connector::connect_logged`], asking the server to resume a session:
    /// `resume` is its token (the last connection's
    /// [`Welcome::session`](Welcome)) and each stream channel's offset
    /// ([`fe_remote_proto::ResumeHandle::offset`]), sent as `Hello.resume`.
    /// [`Connection::resumed`] says whether it did. A server that is missing
    /// or another build is reinstalled first, as on any connect.
    pub fn connect_resuming(
        &self,
        resume: Option<Resume>,
        cancel: &Cancel,
        log: Log,
        on_state: impl Fn(&State) + Send + Sync + 'static,
    ) -> Result<Connection, Failed> {
        let on_state: States = Arc::new(on_state);
        let declined = Arc::new(AtomicBool::new(false));
        let askpass = {
            let (answer, on_state, declined) = (
                self.sign_in.answer.clone(),
                on_state.clone(),
                declined.clone(),
            );
            Askpass::new(
                self.sign_in.helper.clone(),
                self.sign_in.dir.clone(),
                move |request, withdrawn| {
                    on_state(&State::SigningIn {
                        prompt: request.prompt.clone(),
                    });
                    let answered = answer(request, withdrawn);
                    if answered.is_none() && !withdrawn.is_withdrawn() {
                        declined.store(true, Ordering::SeqCst);
                    }
                    answered
                },
            )
        };
        let cut = Arc::<Mutex<Option<Cut>>>::default();
        // At the cancel: the log ends, and the link is cut.
        let hook = cancel.on_cancel({
            let (log, cut) = (log.clone(), cut.clone());
            move || {
                log.end(CANCELLED);
                run_cut(&cut);
            }
        });
        let connect = Connect {
            connector: self,
            resume,
            log,
            on_state,
            askpass,
            declined,
            cancel: cancel.clone(),
            cut,
            cuttable: AtomicBool::new(false),
        };
        let connected = connect.run();
        // Connected, the cut is still the connection's: cancelled before
        // this, it's cut, or about to be; after, the connection stands.
        if !hook.disarm() {
            run_cut(&connect.cut);
            if let Ok(connection) = connected {
                match connect.cuttable.load(Ordering::SeqCst) {
                    true => abort(connection),
                    // Nothing waits on it: it hangs up as it drops.
                    false => drop(connection),
                }
            }
            connect.log.end(CANCELLED);
            return Err(Failed {
                error: ConnectError::Cancelled {
                    host: self.host.clone(),
                },
                log: connect.log.text(),
            });
        }
        drop(lock(&connect.cut).take());
        connected.map_err(|error| Failed {
            error,
            log: connect.log.text(),
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Cuts the link in `cut`, if there's one and it isn't cut yet.
fn run_cut(cut: &Mutex<Option<Cut>>) {
    let cut = lock(cut).take();
    if let Some(cut) = cut {
        cut();
    }
}

/// Ends a connection made as its connect was cancelled, its link cut: the
/// mux sees the link end, which kills the child, and closing reaps it. A
/// graceful close would wait for the host to hang up.
fn abort(connection: Connection) {
    connection.mux().wait_lost();
    connection.close();
}

/// A cancelled connect's last line in its log.
const CANCELLED: &str = "cancelled";

/// One connect's state.
struct Connect<'a> {
    connector: &'a Connector,
    /// `Hello.resume`, for every handshake of this connect.
    resume: Option<Resume>,
    log: Log,
    on_state: States,
    askpass: Askpass,
    /// The user declined a sign-in prompt.
    declined: Arc<AtomicBool>,
    cancel: Cancel,
    /// The link's [`Cut`], from its spawn until it ends or the connect
    /// does, run at the cancel.
    cut: Arc<Mutex<Option<Cut>>>,
    /// The last link spawned had a cut.
    cuttable: AtomicBool,
}

/// A handshake refused by either side, which a reinstall may fix.
struct Refusal {
    theirs: String,
}

impl Connect<'_> {
    fn run(&self) -> Result<Connection, ConnectError> {
        let c = self.connector;
        let build = &c.mux.build;
        let target = match &c.source {
            ServerSource::Dev(path) => {
                let dev = DevServer::read(path).map_err(|error| ConnectError::DevServer {
                    path: path.clone(),
                    error,
                })?;
                Target {
                    dir: dev.dir,
                    payload: Some(dev.payload),
                }
            }
            ServerSource::Release(_) | ServerSource::NoRelease => Target {
                dir: build.clone(),
                payload: None,
            },
        };
        let mut reinstall = false;
        loop {
            let refusal = match self.attempt(&target, reinstall)? {
                Ok(connection) => return Ok(connection),
                Err(refusal) => refusal,
            };
            self.log
                .boot(format!("the handshake was refused: {}", refusal.theirs));
            let theirs = refusal.theirs;
            if matches!(c.source, ServerSource::Dev(_)) {
                return Err(ConnectError::DevServerBuild {
                    theirs,
                    ours: build.clone(),
                });
            }
            if reinstall {
                return Err(ConnectError::StillRefused {
                    host: c.host.clone(),
                    theirs,
                });
            }
            self.state(State::Reinstalling { theirs });
            reinstall = true;
        }
    }

    fn state(&self, state: State) {
        (self.on_state)(&state);
    }

    /// One ssh session: probe, install if need be, and the handshake.
    fn attempt(
        &self,
        target: &Target,
        reinstall: bool,
    ) -> Result<Result<Connection, Refusal>, ConnectError> {
        let c = self.connector;
        let script =
            bootstrap::script(&target.dir, reinstall).ok_or_else(|| ConnectError::Build {
                build: c.mux.build.clone(),
            })?;
        self.go_on()?;
        self.state(State::Connecting);
        self.log.boot(format!(
            "{} (installing to {}{})",
            c.transport.describe(),
            target.dir,
            if reinstall { ", reinstalling" } else { "" }
        ));
        let argv: [&OsStr; 3] = ["sh".as_ref(), "-c".as_ref(), script.as_ref()];
        let mut link =
            (c.transport.spawn(&argv, &self.askpass)).map_err(|error| ConnectError::Spawn {
                what: c.transport.describe(),
                error,
            })?;
        let stderr_done = self.read_stderr(&mut link);
        // A cancel wakes whatever then waits on the host, which ends the
        // child.
        self.cuttable.store(link.cut.is_some(), Ordering::SeqCst);
        *lock(&self.cut) = link.cut.take();
        if self.cancel.is_cancelled() {
            // The hook ran before the cut was there.
            run_cut(&self.cut);
        }
        let outcome = self.drive(link, target, reinstall, &stderr_done);
        if !matches!(outcome, Ok(Ok(_))) {
            drop(lock(&self.cut).take());
            // The child is gone: its last words belong in the log.
            self.stderr_ended(&stderr_done);
        }
        outcome
    }

    /// Fails with [`ConnectError::Cancelled`] once cancelled.
    fn go_on(&self) -> Result<(), ConnectError> {
        match self.cancel.is_cancelled() {
            true => Err(ConnectError::Cancelled {
                host: self.connector.host.clone(),
            }),
            false => Ok(()),
        }
    }

    /// Hangs up and waits for the child to exit, or, cancelled before it
    /// has, kills and reaps it: its status, if it exited.
    fn finish(&self, link: Link) -> Option<ExitStatus> {
        let Link {
            reader: _reader,
            writer,
            mut child,
            keep: _keep,
            cut: _,
        } = link;
        drop(writer);
        let (wake, woken) = mpsc::channel();
        let _hook = self.cancel.on_cancel(move || {
            let _ = wake.send(());
        });
        loop {
            if self.cancel.is_cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => {}
                Err(_) => return None,
            }
            let _ = woken.recv_timeout(EXIT_POLL);
        }
    }

    /// Waits a while for the child's stderr to end, for its last words, or
    /// until it's cancelled: what comes after that isn't logged.
    fn stderr_ended(&self, stderr_done: &mpsc::Receiver<()>) {
        let deadline = std::time::Instant::now() + STDERR_WAIT;
        while !self.cancel.is_cancelled() {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return;
            }
            match stderr_done.recv_timeout(left.min(EXIT_POLL)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// The rest of [`Connect::attempt`], once the link is up.
    fn drive(
        &self,
        mut link: Link,
        target: &Target,
        reinstall: bool,
        stderr_done: &mpsc::Receiver<()>,
    ) -> Result<Result<Connection, Refusal>, ConnectError> {
        let c = self.connector;
        let host = || c.host.clone();
        let probe = match self.probe(&mut link.reader) {
            Ok(Some(probe)) => probe,
            Ok(None) => return Err(self.ssh_failed(link, stderr_done)),
            Err(line) => {
                link.abandon();
                return Err(ConnectError::Bootstrap { host: host(), line });
            }
        };
        self.state(State::Probing(probe.clone()));
        let Some(asset) = Asset::for_host(&probe.os, &probe.arch) else {
            link.abandon();
            return Err(ConnectError::Unsupported {
                os: probe.os,
                arch: probe.arch,
            });
        };
        if matches!(c.source, ServerSource::NoRelease) {
            // Even with a server there: another checkout's build can have
            // the same id.
            link.abandon();
            return Err(ConnectError::NoRelease { asset });
        }

        let mut sent = Ok(());
        if !probe.present || reinstall {
            let payload = match (&c.source, &target.payload) {
                (_, Some(payload)) => payload.clone(),
                // A cancel stops the download, through its own token.
                (ServerSource::Release(release), None) => {
                    match release(asset).and_then(|archive| Payload::archive(&archive)) {
                        Ok(payload) => payload,
                        Err(error) => {
                            link.abandon();
                            return Err(ConnectError::Archive { asset, error });
                        }
                    }
                }
                (_, None) => {
                    link.abandon();
                    return Err(ConnectError::NoRelease { asset });
                }
            };
            sent = self.upload(&mut link.writer, &payload);
            if let Err(error) = self.go_on() {
                // The script is still reading the archive, unless the link
                // was cut.
                link.abandon();
                return Err(error);
            }
        }

        match read_line(&mut link.reader).map(|line| line.map(|l| (Line::parse(&l), l))) {
            Ok(Some((Some(Ok(Line::Ready)), line))) => self.log.boot(line),
            Ok(Some((Some(Ok(Line::Error(message))), line))) => {
                self.log.boot(line);
                self.finish(link);
                return Err(ConnectError::Install {
                    host: host(),
                    message,
                });
            }
            Ok(Some((_, line))) => {
                link.abandon();
                return Err(ConnectError::Bootstrap { host: host(), line });
            }
            Ok(None) | Err(_) => {
                self.finish(link);
                self.stderr_ended(stderr_done);
                let message = match (sent, self.log.stderr().pop()) {
                    (Err(e), _) => format!("the upload failed: {e}"),
                    (Ok(()), Some(line)) => line,
                    (Ok(()), None) => "the bootstrap ended without starting the server".into(),
                };
                return Err(ConnectError::Install {
                    host: host(),
                    message,
                });
            }
        }

        self.state(State::Starting);
        let (link, keep) = link.into_proto();
        let resume = self.resume.clone();
        match Mux::client(link, client_config(&c.mux), c.location.clone(), resume) {
            Ok((mux, welcome)) => {
                let resumed = (self.resume.as_ref()).is_some_and(|r| r.session == welcome.session);
                self.log
                    .boot(format!("connected to build {}", welcome.build));
                if self.resume.is_some() {
                    self.log.boot(match resumed {
                        true => "resumed the session",
                        false => "the session was gone: started a fresh one",
                    });
                }
                self.state(State::Connected);
                Ok(Ok(Connection {
                    mux,
                    welcome,
                    resumed,
                    log: self.log.clone(),
                    _keep: Mutex::new(keep),
                }))
            }
            Err(HandshakeError::Mismatch { build, .. }) => Ok(Err(Refusal { theirs: build })),
            Err(HandshakeError::Refused(reason)) => Ok(Err(Refusal {
                theirs: server_build(&reason).unwrap_or(reason),
            })),
            Err(error) => Err(ConnectError::Handshake {
                host: host(),
                error,
            }),
        }
    }

    /// Copies the child's stderr, if piped, into the log on a thread of its
    /// own; the receiver hears when it ends.
    fn read_stderr(&self, link: &mut Link) -> mpsc::Receiver<()> {
        let (done, ended) = mpsc::channel();
        if let Some(stderr) = link.child.stderr.take() {
            let log = self.log.clone();
            let copy = move || {
                // Bytes, not `lines`: a path in a message needn't be UTF-8,
                // and the lines after it still count.
                let mut stderr = BufReader::new(stderr);
                let mut line = Vec::new();
                while matches!(read_cut_line(&mut stderr, &mut line), Ok(true)) {
                    let mut text = String::from_utf8_lossy(&line).into_owned();
                    // A character cut short, or bytes that aren't UTF-8,
                    // read longer than they are.
                    text.truncate(text.floor_char_boundary(MAX_LINE));
                    text.truncate(text.trim_end_matches('\r').len());
                    log.push(text, true);
                }
                let _ = done.send(());
            };
            // One that can't start leaves the log without stderr, and
            // nothing to wait for.
            let _ = std::thread::Builder::new()
                .name("remote-ssh-stderr".into())
                .spawn(copy);
        }
        ended
    }

    /// The probe line, after any greeting: `Ok(None)` if the output ended
    /// first, and `Err` with the line if the script said something else.
    fn probe(&self, reader: &mut dyn Read) -> Result<Option<Probe>, String> {
        for _ in 0..MAX_GREETING {
            let line = match read_line(reader) {
                Ok(Some(line)) => line,
                Ok(None) | Err(_) => return Ok(None),
            };
            match Line::parse(&line) {
                Some(Ok(Line::Probe(probe))) => {
                    self.log.boot(line);
                    return Ok(Some(probe));
                }
                Some(Ok(_) | Err(_)) => return Err(line),
                None => self.log.push(format!("host: {line}"), false),
            }
        }
        Err("the host printed too much before the bootstrap".into())
    }

    /// Sends `<size> <sha256>` and the archive, reporting progress. Stops
    /// at the first failed write, as the script has ended and says why, or
    /// once cancelled.
    fn upload(&self, writer: &mut dyn Write, payload: &Payload) -> io::Result<()> {
        let total = payload.bytes.len() as u64;
        self.log
            .boot(format!("sending {total} bytes, SHA-256 {}", payload.sha256));
        self.state(State::Uploading { sent: 0, total });
        writer.write_all(format!("{total} {}\n", payload.sha256).as_bytes())?;
        let mut sent = 0;
        for chunk in payload.bytes.chunks(UPLOAD_CHUNK) {
            if self.cancel.is_cancelled() {
                return Err(io::Error::other(CANCELLED));
            }
            writer.write_all(chunk)?;
            sent += chunk.len() as u64;
            self.state(State::Uploading { sent, total });
        }
        writer.flush()
    }

    /// Why ssh ended before the bootstrap spoke (design § 2.4).
    fn ssh_failed(&self, link: Link, stderr_done: &mpsc::Receiver<()>) -> ConnectError {
        let status = self.finish(link);
        self.stderr_ended(stderr_done);
        let host = self.connector.host.clone();
        let stderr = self.log.stderr();
        let said = |text: &str| stderr.iter().any(|line| line.contains(text));
        if self.declined.load(Ordering::SeqCst) {
            return ConnectError::SignIn { host };
        }
        if said("REMOTE HOST IDENTIFICATION HAS CHANGED") {
            return ConnectError::HostKeyChanged { host };
        }
        if said("Permission denied (")
            || said("Too many authentication failures")
            || said("Host key verification failed")
        {
            return ConnectError::SignIn { host };
        }
        let line = (stderr.iter().rev())
            .find(|line| !line.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| exited(&self.connector.transport.describe(), status));
        ConnectError::Ssh { host, line }
    }
}

fn exited(what: &str, status: Option<ExitStatus>) -> String {
    match status {
        Some(status) => format!("{what} ended ({status})"),
        None => format!("{what} ended"),
    }
}

/// The server's build in a refusal's reason, as fe-remote-proto words it:
/// `client protocol 1 build "A", server protocol 1 build "B"`.
pub fn server_build(reason: &str) -> Option<String> {
    let server = &reason[reason.find("server protocol ")?..];
    let build = &server[server.find("build \"")? + "build \"".len()..];
    Some(build[..build.find('"')?].to_owned())
}

/// The handshake's config. The only requests this side takes from the host
/// are its [`OPEN_REQUESTS`] to open files (`Connection::next_open`): one
/// more than that waiting loses the link.
fn client_config(mux: &Config) -> Config {
    Config {
        accept_cap: OPEN_REQUESTS,
        ..mux.clone()
    }
}

/// Reads one line into `line`, without its newline and cut at [`MAX_LINE`]
/// bytes: the rest of a longer one is read and dropped. False at the end.
fn read_cut_line(reader: &mut impl io::BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    line.clear();
    let mut any = false;
    loop {
        let buf = match reader.fill_buf() {
            Ok([]) => return Ok(any),
            Ok(buf) => buf,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        any = true;
        let newline = buf.iter().position(|&b| b == b'\n');
        let part = &buf[..newline.unwrap_or(buf.len())];
        line.extend_from_slice(&part[..part.len().min(MAX_LINE - line.len())]);
        let used = newline.map_or(buf.len(), |n| n + 1);
        reader.consume(used);
        if newline.is_some() {
            return Ok(true);
        }
    }
}

/// One line, read a byte at a time so nothing past it is taken from the
/// pipe: the rest is the protocol's. `None` at the end.
fn read_line(reader: &mut dyn Read) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut byte = [0];
    while line.len() < MAX_LINE {
        match reader.read(&mut byte) {
            Ok(0) if line.is_empty() => return Ok(None),
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => line.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let line = String::from_utf8_lossy(&line);
    Ok(Some(line.trim_end_matches('\r').to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_runs_once_at_the_cancel_or_at_once_after_it_and_never_once_dropped() {
        let cancel = Cancel::new();
        let ran = Arc::new(Mutex::new(Vec::new()));
        let hook = |name: &'static str| {
            let ran = ran.clone();
            move || ran.lock().unwrap().push(name)
        };
        let _kept = cancel.on_cancel(hook("kept"));
        drop(cancel.on_cancel(hook("dropped")));
        cancel.cancel();
        cancel.cancel();
        assert_eq!(*ran.lock().unwrap(), ["kept"]);
        let _after = cancel.on_cancel(hook("after"));
        assert_eq!(*ran.lock().unwrap(), ["kept", "after"]);
    }

    #[test]
    fn nothing_is_logged_after_the_last_line() {
        let log = Log::default();
        log.boot("probe");
        log.end(CANCELLED);
        log.push("ssh: Killed".into(), true);
        log.end(CANCELLED);
        assert_eq!(log.text(), "bootstrap: probe\ncancelled\n");
        assert_eq!(log.stderr(), Vec::<String>::new());
    }

    #[test]
    fn the_last_line_is_last_and_once_whatever_else_writes_meanwhile() {
        for _ in 0..50 {
            let log = Log::default();
            let writers: Vec<_> = (0..4)
                .map(|n| {
                    let log = log.clone();
                    std::thread::spawn(move || {
                        for i in 0..200 {
                            log.push(format!("ssh {n}: {i}"), true);
                        }
                    })
                })
                .collect();
            let enders: Vec<_> = (0..2)
                .map(|_| {
                    let log = log.clone();
                    std::thread::spawn(move || log.end(CANCELLED))
                })
                .collect();
            for thread in writers.into_iter().chain(enders) {
                thread.join().unwrap();
            }
            let text = log.text();
            let lines: Vec<_> = text.lines().collect();
            assert_eq!(lines.last(), Some(&CANCELLED));
            assert_eq!(lines.iter().filter(|line| **line == CANCELLED).count(), 1);
        }
    }

    #[test]
    fn a_disarmed_hook_says_whether_the_cancel_came_first() {
        let cancel = Cancel::new();
        assert!(cancel.on_cancel(|| {}).disarm(), "before");
        let hook = cancel.on_cancel(|| {});
        cancel.cancel();
        assert!(!hook.disarm(), "after");
        assert!(!cancel.on_cancel(|| {}).disarm(), "made after");
    }

    #[test]
    fn the_client_lets_no_more_requests_wait_than_the_host_asks_at_once() {
        let mux = Config::default();
        assert_ne!(mux.accept_cap, OPEN_REQUESTS);
        assert_eq!(client_config(&mux).accept_cap, OPEN_REQUESTS);
    }

    #[test]
    fn a_line_is_cut_only_past_max_line() {
        let fits = vec![b'a'; MAX_LINE];
        let long = vec![b'b'; 3 * MAX_LINE];
        let input = [&fits[..], b"\n", &long, b"\n\nend"].concat();
        // A buffer shorter than a line, so one comes in many parts.
        let mut reader = BufReader::with_capacity(100, &input[..]);
        let mut lines = Vec::new();
        let mut line = Vec::new();
        while read_cut_line(&mut reader, &mut line).unwrap() {
            lines.push(line.clone());
        }
        let cut = vec![b'b'; MAX_LINE];
        assert_eq!(lines, [fits, cut, Vec::new(), b"end".to_vec()]);
    }
}
