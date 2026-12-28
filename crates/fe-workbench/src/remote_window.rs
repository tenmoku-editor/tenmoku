//! Remote windows (docs/decisions/j8wvgszah0-remote-development.md § 6,
//! § 11; docs/designs/remote-development.md § 1, § 3, § 4): a window whose
//! root is an `ssh://` location works through a [`RemoteHost`] on that
//! host's connection, which every window on the host shares.
//!
//! - **The link.** Each host has one [`RemoteLink`] while a window on it
//!   is open: its connection, where the connect is ([`PillState`], which
//!   the window's [`RemotePill`] shows), and the connection log for Show
//!   Log. A window's hosts are the link's from the start
//!   ([`remote_hosts`]): until the first connect finishes, a call to its
//!   files, watch or search waits for it (they run off the UI thread, as
//!   their traits say), and a pty or process start, which may be the UI
//!   thread's, fails at once. A connect that fails, or is cancelled, fails
//!   them. The connection goes once the host's last window closes.
//! - **The connect** runs once a window joins the link ([`attach_remote`]):
//!   the system ssh, its sign-in prompts in that window as git's are
//!   ([`crate::git_askpass`]), installing the server from
//!   `remote.dev_server`, read from user settings, or the release download.
//!   The steps are the pill's Connecting and Installing. A failure is
//!   Disconnected, with a notice of why, and its window's calls fail until
//!   Reconnect, which starts a fresh session.
//! - **Ports** (D § 8): each connection forwards the `remote.ports` entries
//!   and offers the ports the session's programs listen on
//!   ([`crate::remote_ports`]), with the toasts in the link's first window.
//!   A resumed link keeps both; a disconnect drops them, and the next
//!   connection makes them again. The pill counts the forwards, and each
//!   window's Ports tab ([`crate::ports_panel`]) lists them with the ports
//!   heard of ([`RemoteLink::port_rows`]).
//! - **A dropped link** (D § 7): EOF, or the heartbeat's missed pongs, puts
//!   every window on the host in Reconnecting, with one toast, kept in the
//!   inbox, and the link is dialed again on [`fe_remote_client::Backoff`]'s
//!   schedule, each attempt asking to resume the session (Reconnect Now
//!   dials at once; a sign-in prompt waiting pauses it; an install on the
//!   way shows Installing). Calls wait for the next connection meanwhile,
//!   typing never does. Resumed, the connection goes into the window's
//!   [`fe_remote_client::Conn`], where the reads waiting run again, the
//!   toast is resolved, and each window re-stats its open files as on
//!   focus. The grace (`remote.reconnect_grace`) ending, or the host
//!   answering with a fresh session, is Disconnected; a Reconnect after
//!   that starts a fresh session, and each window's tree lists again.
//! - **Ways in** ([`open_remote`]): the CLI's and the IPC handoff's
//!   `ssh://` targets, a remote recent, and a window remote at the last
//!   quit. A location some window is on already brings that window up.
//!   Otherwise a window opens on it through the app's opener
//!   ([`set_remote_window_opener`]), in Connecting. A location that turns
//!   out to be a file once the host answers opens in the window on a
//!   folder above it on that host, else in a new window on its folder,
//!   and the window opened for it closes; with the host connected
//!   already, that's asked before any window opens.
//! - **The Open Remote sheet** (`remote_connect.rs`) connects a
//!   host's link before any window is on it ([`connect_for_sheet`]), ssh's
//!   prompts in the sheet's window, and following the connect's finer
//!   steps ([`ConnectStep`]); a link the sheet leaves that no window uses
//!   goes ([`leave_from_sheet`]). Its Open opens the folder on that link
//!   ([`open_from_sheet`]): a window opens on it through the app's opener,
//!   and the sheet's window, if it was empty, closes in its favour.
//! - **A remote terminal's `tenmoku file.rs`** (phase 7, [`opens`]) is a
//!   request from the host over the connection, which the link takes: the
//!   files open in the window the terminal is in, which each window's ptys
//!   name in their environment, and one that waits is answered once the
//!   files' tabs have closed.
//! - **The window** records its location in Open Recent (in place of the
//!   host path its open recorded as a local folder) and in its saved
//!   layout, so the next launch reopens it remote.
//!
//! Remote hosts are unix's ([`fe_remote_client`]): elsewhere a remote
//! location says it can't be opened.

#[cfg(unix)]
use std::path::Path;
use std::{
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use fe_host::{HostId, HostSet, ProjectLocation, RemotePath};
use fe_remote_client::{Connection, Failed, State};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, Global, Task, WeakEntity,
    Window, WindowHandle,
};
use kiln_l10n::{tr, verbatim};

#[cfg(unix)]
use crate::remote_ports::{self, RemotePorts};
use crate::{
    Workbench,
    ports_panel::PortRow,
    remote_pill::{PillAction, PillState, RemotePill},
};

/// What a connect is given ([`Dialer`]).
pub struct Dial {
    pub host: HostId,
    /// The root of the window the connect is for, which the handshake
    /// names.
    pub path: RemotePath,
    /// Where ssh's sign-in prompts go: the window's, as git's do. The
    /// connect reports Needs sign-in while one waits.
    pub sign_in: Option<fe_remote_client::SignIn>,
    /// `remote.dev_server`, from user settings.
    pub dev_server: Option<PathBuf>,
    /// `remote.reconnect_grace`, in minutes, from user settings: sent as
    /// `Hello.reconnect_grace`, so the server keeps the session as long as
    /// the window keeps trying.
    pub reconnect_grace: u32,
    /// Told each step, from the connect's threads.
    pub on_state: Arc<dyn Fn(PillState) + Send + Sync>,
    /// Told each finer step, as the Open Remote sheet's status line says
    /// it ([`ConnectStep`]), from the connect's threads: a dialer tells it
    /// as well as `on_state`, which the pill shows.
    pub on_step: Arc<dyn Fn(ConnectStep) + Send + Sync>,
    /// Cancelled by the pill's Cancel, or as the link goes: the connect
    /// then stops what it's doing (ssh, a sign-in prompt, the server's
    /// download or upload) and fails soon after.
    pub cancel: fe_remote_client::Cancel,
    /// The session to resume, sent as `Hello.resume`, for a reconnect
    /// after the link dropped (D § 7); `None` for a fresh session.
    pub resume: Option<fe_remote_proto::Resume>,
    /// The connect's log, read live by Show Log while it runs: a dialer
    /// writes it, or hands it to the connector.
    pub log: fe_remote_client::Log,
}

/// A connect's step as the Open Remote sheet tells it (design § 2.2),
/// finer than the pill's [`PillState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectStep {
    /// The connect's own state: ssh starting, a sign-in prompt, the probe,
    /// the upload, a refused handshake's reinstall, the server starting.
    State(State),
    /// The server's release being fetched for `asset`: `version` is the
    /// release's.
    Fetching {
        version: String,
        asset: fe_remote_client::Asset,
        fetching: fe_remote_client::Fetching,
    },
}

impl ConnectStep {
    /// Whether the step installs the server, as only a first connect to a
    /// host for this version does (design § 3): the probe finding none,
    /// the download, or the upload.
    pub fn installs(&self) -> bool {
        match self {
            ConnectStep::State(State::Probing(probe)) => !probe.present,
            ConnectStep::State(State::Uploading { .. }) | ConnectStep::Fetching { .. } => true,
            ConnectStep::State(_) => false,
        }
    }
}

/// What a connect's threads tell the link, in the order they told it.
enum Report {
    Pill(PillState),
    Step(ConnectStep),
    /// The user cancelled a sign-in prompt (Esc, or focus leaving it), as
    /// opposed to the connect withdrawing it.
    SignInCancelled,
}

/// Connects to a host, blocking until connected or failed: ssh
/// ([`ssh_dialer`]), or a test's link.
pub type Dialer = Arc<dyn Fn(Dial) -> Result<Connection, Failed> + Send + Sync>;

struct DialerGlobal(Dialer);

impl Global for DialerGlobal {}

/// Has remote windows connect through `dialer` in place of ssh.
#[doc(hidden)]
pub fn set_dialer(cx: &mut App, dialer: Dialer) {
    cx.set_global(DialerGlobal(dialer));
}

/// Has each dial run on a thread of its own, so that one waiting on a
/// sign-in prompt leaves the test's thread free to answer it. The window's
/// reads fail instead of waiting on such a connect.
#[cfg(all(test, unix))]
pub(crate) fn dial_on_a_thread(cx: &mut App) {
    cx.set_global(DialOnAThread);
}

#[cfg(all(test, unix))]
struct DialOnAThread;

#[cfg(all(test, unix))]
impl Global for DialOnAThread {}

/// Has each connect's dialer run on a thread of its own, as a test's that
/// holds at each step must: a test's background work runs on the test's
/// thread, which a dialer waiting there would stall.
#[cfg(all(test, unix))]
pub(crate) fn dial_on_threads(cx: &mut App) {
    cx.set_global(DialOnThreads);
}

#[cfg(test)]
struct DialOnThreads;

#[cfg(test)]
impl Global for DialOnThreads {}

/// Runs `dialer` on `dial` off the UI thread.
fn run_dial(dialer: Dialer, dial: Dial, cx: &App) -> Task<Result<Connection, Failed>> {
    #[cfg(test)]
    if cx.has_global::<DialOnThreads>() || dial_on_a_thread_set(cx) {
        let (sent, ended) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = sent.send(dialer(dial));
        });
        return cx.background_spawn(async move { ended.await.expect("the dial's thread ended") });
    }
    cx.background_spawn(async move { dialer(dial) })
}

#[cfg(all(test, unix))]
fn dial_on_a_thread_set(cx: &App) -> bool {
    cx.has_global::<DialOnAThread>()
}

#[cfg(all(test, not(unix)))]
fn dial_on_a_thread_set(_: &App) -> bool {
    false
}

/// The dialer remote windows connect through, for a test's dialer to
/// wrap.
#[cfg(all(test, unix))]
pub(crate) fn current_dialer(cx: &App) -> Dialer {
    dialer(cx)
}

fn dialer(cx: &App) -> Dialer {
    match cx.try_global::<DialerGlobal>() {
        Some(DialerGlobal(dialer)) => dialer.clone(),
        None => ssh_dialer(),
    }
}

/// What opens a window on a remote location: the app's, which gives it
/// its saved layout and settings.
type Opener = Rc<dyn Fn(ProjectLocation, &mut App) -> Option<WindowHandle<Workbench>>>;

struct OpenerGlobal(Opener);

impl Global for OpenerGlobal {}

/// Has [`open_remote`] open a window on a remote location through `open`,
/// which builds it with [`remote_hosts`] and [`attach_remote`].
pub fn set_remote_window_opener(
    cx: &mut App,
    open: impl Fn(ProjectLocation, &mut App) -> Option<WindowHandle<Workbench>> + 'static,
) {
    cx.set_global(OpenerGlobal(Rc::new(open)));
}

/// The step of a connect `state` is, as the pill shows it: `None` for
/// `Connected`, which the connect's end says.
pub fn pill_state_of(state: &State) -> Option<PillState> {
    Some(match state {
        State::Connecting | State::Probing(_) | State::Reinstalling { .. } | State::Starting => {
            PillState::Connecting
        }
        State::SigningIn { .. } => PillState::NeedsSignIn,
        State::Uploading { sent, total } => PillState::Installing {
            percent: percent(*sent, Some(*total)),
        },
        State::Connected => return None,
    })
}

/// `done` of `total` as a whole percentage, if `total` is known.
pub(crate) fn percent(done: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|&total| total > 0)?;
    Some((done.min(total) * 100 / total) as u8)
}

/// A remote path as a window's root and its files' paths are held: its
/// bytes, as paths in a remote window are (D § 6).
pub fn root_path(path: &RemotePath) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(path.as_bytes()))
    }
    #[cfg(not(unix))]
    PathBuf::from(path.to_string())
}

/// What runs once a link connects.
type Then = Box<dyn FnOnce(&mut App)>;

/// A dropped link being tried again (D § 7, "Backoff"): each attempt a
/// fresh connect asking to resume the session, after 1, 2, 4, 8 and 15 s,
/// then every 30 s, until the grace (`remote.reconnect_grace`) ends.
struct Reconnecting {
    backoff: fe_remote_client::Backoff,
    /// The attempts made, and the one due.
    attempts: u32,
    /// The wait before the attempt due, as the pill shows it: zero while
    /// it runs.
    next_in: Duration,
    /// Waits out the backoff, then dials.
    _timer: Task<()>,
    /// Ends the reconnecting once the grace is over, whatever is under way
    /// then: a wait, or an attempt stuck on its handshake, an install or a
    /// sign-in prompt, which it cancels.
    _grace: Task<()>,
}

/// What a connection does about ports.
#[cfg(unix)]
struct Ports {
    /// Offers the ports the host reports, and holds the forwards.
    detected: Entity<RemotePorts>,
    forwards: Arc<fe_remote_client::Forwards>,
    /// Tells the link's observers (the pill, the Ports tabs) of a change.
    _changed: gpui::Subscription,
}

/// A host's connection, shared by every window on it.
pub(crate) struct RemoteLink {
    host: HostId,
    /// The root the connect's handshake names: the first window's.
    path: RemotePath,
    state: PillState,
    /// What its windows' hosts call through.
    #[cfg(unix)]
    pending: Arc<pending::Pending>,
    #[cfg(unix)]
    conn: Option<fe_remote_client::Conn>,
    /// The connection's port forwards and detected ports, until it
    /// disconnects.
    #[cfg(unix)]
    ports: Option<Ports>,
    /// The Ports tab's rows, in place of the connection's: the
    /// screenshots' ([`show_remote_ports`]).
    shown_ports: Option<Vec<PortRow>>,
    /// The connect's steps and how it ended, until there's a connection,
    /// whose own log Show Log shows then; once that connection has gone,
    /// its log, kept, and how it went.
    log: String,
    /// Counts connects, so the end of one cancelled or overtaken is
    /// dropped.
    attempt: u64,
    dialing: bool,
    /// Cancels the connect in progress.
    cancel: Option<fe_remote_client::Cancel>,
    /// The log of the connect in progress, or the last, which Show Log
    /// reads while it runs.
    pub(crate) live: fe_remote_client::Log,
    /// Woken with each step and line of a connect, and at its end, for
    /// the Show Log tabs following it.
    followers: Arc<Mutex<Vec<async_channel::Sender<()>>>>,
    /// The connect cancelled last, whose log, ending `cancelled`, Show Log
    /// shows once it has ended, if no other has started.
    cancelled: Option<u64>,
    /// Nothing has connected it, or tried to.
    fresh: bool,
    /// What opens ptys for each window it has given hosts to, by the id
    /// the window's terminals name it with.
    #[cfg(unix)]
    given: Vec<(u64, std::sync::Weak<pending::PendingHost>)>,
    #[cfg(unix)]
    next_given: u64,
    /// Held by each of the host's requests to open files until it's
    /// answered.
    #[cfg(unix)]
    opening: Rc<()>,
    /// The windows on it, each with its workbench.
    windows: Vec<(AnyWindowHandle, WeakEntity<Workbench>)>,
    /// The window whose askpass the connect asks through.
    prompting: Option<AnyWindowHandle>,
    /// The windows whose Open Remote sheets use it ([`connect_for_sheet`]),
    /// none of them on the host: one's askpass may be the connect's, and
    /// the link stays while any does.
    sheets: Vec<(AnyWindowHandle, WeakEntity<Workbench>)>,
    /// The user cancelled a sign-in prompt of the connect in progress.
    sign_in_cancelled: bool,
    /// Why the last connect failed, until the next starts.
    failure: Option<fe_remote_client::ConnectError>,
    /// The connect's latest finer step, for the sheet's status line; none
    /// before the connect tells one.
    connect_step: Option<ConnectStep>,
    /// The connect is installing the server: a first connect to the host
    /// for this version (design § 3).
    installs: bool,
    /// What runs once it's connected: the checks of roots that may be
    /// files.
    on_connected: Vec<Then>,
    /// The session of the last connection, which a reconnect asks to
    /// resume.
    session: Option<fe_remote_proto::SessionToken>,
    /// While the dropped link is tried again ([`PillState::Reconnecting`]).
    reconnecting: Option<Reconnecting>,
    /// The toast saying the link was lost, until it's back or given up.
    lost_toast: Option<(
        WeakEntity<crate::workbench::toast::ToastLayer>,
        crate::workbench::toast::ToastId,
    )>,
    _dial: Option<Task<()>>,
    /// Waits for the link to drop. Dropped, it lets the connection go.
    _lost: Option<Task<()>>,
    /// Takes the host's requests to open files.
    _opens: Option<Task<()>>,
}

impl RemoteLink {
    fn new(host: HostId, path: RemotePath) -> Self {
        Self {
            host,
            path,
            state: PillState::Connecting,
            #[cfg(unix)]
            pending: Arc::default(),
            #[cfg(unix)]
            conn: None,
            #[cfg(unix)]
            ports: None,
            shown_ports: None,
            log: String::new(),
            attempt: 0,
            dialing: false,
            cancel: None,
            live: fe_remote_client::Log::default(),
            followers: Arc::default(),
            cancelled: None,
            fresh: true,
            #[cfg(unix)]
            given: Vec::new(),
            #[cfg(unix)]
            next_given: 0,
            #[cfg(unix)]
            opening: Rc::default(),
            windows: Vec::new(),
            prompting: None,
            sheets: Vec::new(),
            sign_in_cancelled: false,
            failure: None,
            connect_step: None,
            installs: false,
            on_connected: Vec::new(),
            session: None,
            reconnecting: None,
            lost_toast: None,
            _dial: None,
            _lost: None,
            _opens: None,
        }
    }

    /// The host as typed: what the pill and its words name.
    pub(crate) fn host_label(&self) -> String {
        self.host.destination()
    }

    /// The host it's the connection to.
    #[cfg(any(unix, test))]
    pub(crate) fn host(&self) -> &HostId {
        &self.host
    }

    /// The pill's state, with the heartbeat's latest round trip while
    /// connected.
    pub(crate) fn pill_state(&self) -> PillState {
        match &self.state {
            #[cfg(unix)]
            PillState::Connected { rtt, ports } => PillState::Connected {
                rtt: (self.conn.as_ref())
                    .and_then(|conn| conn.current())
                    .and_then(|connection| connection.mux().rtt())
                    .map(|rtt| rtt.latest)
                    .or(*rtt),
                ports: *ports,
            },
            state => state.clone(),
        }
    }

    /// Puts the pill in `state`, as the screenshots and the port forwards
    /// (phase 10) do.
    pub(crate) fn set_state(&mut self, state: PillState, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
        cx.refresh_windows();
    }

    /// The connection log: the connection's own once connected (ssh's
    /// stderr and the bootstrap's transcript), else the connect's.
    pub(crate) fn log(&self) -> String {
        #[cfg(unix)]
        if self.is_connected()
            && let Some(connection) = self.conn.as_ref().and_then(|conn| conn.current())
        {
            let log = connection.log();
            if !log.is_empty() {
                return log;
            }
        }
        match self.dialing {
            // The connect's steps, and its lines so far.
            true => format!("{}{}", self.log, self.live.text()),
            false => self.log.clone(),
        }
    }

    /// Drops the dial in progress without running it, so the connect stays
    /// pending: a test's dial runs on its thread, where a window waiting on
    /// the connect can't be left, so the host's reads fail meanwhile.
    #[cfg(all(test, unix))]
    pub(crate) fn stall_dial(&mut self) {
        self._dial = None;
        // The window's reads fail at once instead of waiting on it.
        self.pending.failed();
    }

    /// Reports `state` for the dial in progress, as its connect does: a
    /// test's stalled dial ([`Self::stall_dial`]) waiting on a sign-in
    /// prompt, which a test's thread can't leave waiting.
    #[cfg(all(test, unix))]
    pub(crate) fn dial_reports(&mut self, state: PillState, cx: &mut Context<Self>) {
        self.step(self.attempt, state, cx);
    }

    /// The window Sign In brings forward.
    #[cfg(all(test, unix))]
    pub(crate) fn prompting(&self) -> Option<AnyWindowHandle> {
        self.prompting
    }

    /// The connect's latest finer step ([`ConnectStep`]), if it has told
    /// one.
    #[cfg(any(unix, test))]
    pub(crate) fn connect_step(&self) -> Option<&ConnectStep> {
        self.connect_step.as_ref()
    }

    /// Whether the connect, or the last, installs the server: a first
    /// connect to the host for this version.
    #[cfg(any(unix, test))]
    pub(crate) fn installs(&self) -> bool {
        self.installs
    }

    /// Whether a connect is under way.
    #[cfg(any(unix, test))]
    pub(crate) fn is_dialing(&self) -> bool {
        self.dialing
    }

    /// Why the last connect failed, until the next starts.
    #[cfg(any(unix, test))]
    pub(crate) fn failure(&self) -> Option<&fe_remote_client::ConnectError> {
        self.failure.as_ref()
    }

    /// Whether the user cancelled a sign-in prompt of the connect in
    /// progress, or the last.
    #[cfg(any(unix, test))]
    pub(crate) fn sign_in_cancelled(&self) -> bool {
        self.sign_in_cancelled
    }

    /// The connection its windows call over, once there's been one.
    #[cfg(all(test, unix))]
    pub(crate) fn conn(&self) -> Option<fe_remote_client::Conn> {
        self.conn.clone()
    }

    /// Wakes the tabs following the log.
    fn wake(&self) {
        wake_all(&self.followers);
    }

    /// A tab following the log: woken with each line and step of a connect
    /// and at its end, across connects.
    pub(crate) fn follow(&self) -> async_channel::Receiver<()> {
        let (wake, woken) = async_channel::bounded(1);
        (self
            .followers
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .push(wake);
        woken
    }

    fn note(&mut self, line: impl AsRef<str>) {
        self.log.push_str(line.as_ref());
        self.log.push('\n');
    }

    /// How many of the host's requests to open files are unanswered.
    #[cfg(all(test, unix))]
    pub(crate) fn unanswered_opens(&self) -> usize {
        Rc::strong_count(&self.opening) - 1
    }

    /// The hosts a window on it works through, the window's own: its ptys
    /// name it.
    fn hosts(&mut self) -> HostSet {
        #[cfg(unix)]
        {
            let id = self.next_given;
            self.next_given += 1;
            let host = Arc::new(pending::PendingHost::new(self.pending.clone(), id));
            self.given.retain(|(_, host)| host.strong_count() > 0);
            self.given.push((id, Arc::downgrade(&host)));
            pending::host_set(host)
        }
        #[cfg(not(unix))]
        crate::local_hosts()
    }

    /// Connects, unless it's connected or connecting, with ssh's prompts
    /// in `prompting`.
    fn connect(&mut self, prompting: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        if self.dialing || self.is_connected() {
            return;
        }
        // A fresh session, whatever a drop was trying to resume.
        self.reconnecting = None;
        self.fresh = false;
        self.prompting = prompting;
        self.failure = None;
        self.state = PillState::Connecting;
        self.log.clear();
        #[cfg(unix)]
        self.pending.wait();
        self.dial(None, prompting, cx);
        // As `stall_dial` does: the test's thread runs the window's reads,
        // and one waiting on the connect would leave no one to answer it.
        #[cfg(all(test, unix))]
        if cx.has_global::<DialOnAThread>() {
            self.pending.failed();
        }
    }

    /// Starts a connect, asking to resume `resume` if given, with ssh's
    /// prompts in `prompting`.
    fn dial(
        &mut self,
        resume: Option<fe_remote_proto::Resume>,
        prompting: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        self.attempt += 1;
        self.dialing = true;
        self.cancelled = None;
        cx.notify();
        cx.refresh_windows();
        self.connect_step = None;
        self.installs = false;
        self.sign_in_cancelled = false;
        let (reports, stepped) = async_channel::unbounded();
        let on_state: Arc<dyn Fn(PillState) + Send + Sync> = Arc::new({
            let reports = reports.clone();
            move |state| {
                reports.try_send(Report::Pill(state)).ok();
            }
        });
        let on_step: Arc<dyn Fn(ConnectStep) + Send + Sync> = Arc::new({
            let reports = reports.clone();
            move |step| {
                reports.try_send(Report::Step(step)).ok();
            }
        });
        let sign_in = prompting
            .and_then(|window| self.sign_in(window, on_state.clone(), cx))
            .map(|sign_in| {
                // A prompt the user cancelled, rather than one the connect
                // withdrew, is told: the Open Remote sheet takes it as Esc.
                let answer = sign_in.answer;
                fe_remote_client::SignIn {
                    answer: Arc::new(move |request, withdrawn| {
                        let answered = answer(request, withdrawn);
                        if answered.is_none() && !withdrawn.is_withdrawn() {
                            reports.try_send(Report::SignInCancelled).ok();
                        }
                        answered
                    }),
                    ..sign_in
                }
            });
        let dev_server = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .and_then(|settings| settings.settings().remote.dev_server.clone());
        let reconnect_grace = reconnect_grace(cx);
        let cancel = fe_remote_client::Cancel::new();
        self.cancel = Some(cancel.clone());
        self.live = fe_remote_client::Log::default();
        self.live.watch({
            let followers = self.followers.clone();
            move || wake_all(&followers)
        });
        let dial = Dial {
            log: self.live.clone(),
            host: self.host.clone(),
            path: self.path.clone(),
            sign_in,
            dev_server,
            reconnect_grace,
            on_state,
            on_step,
            cancel,
            resume,
        };
        let connecting = run_dial(dialer(cx), dial, cx);
        let attempt = self.attempt;
        self._dial = Some(cx.spawn(async move |link, cx| {
            use futures::FutureExt as _;
            let mut connecting = connecting.fuse();
            let ended = loop {
                futures::select_biased! {
                    ended = connecting => break ended,
                    report = stepped.recv().fuse() => match report {
                        Ok(report) => {
                            let stepped = |link: &mut Self, cx: &mut Context<Self>| link.report(attempt, report, cx);
                            if link.update(cx, stepped).is_err() {
                                return;
                            }
                        }
                        // The connect is over: its end is next.
                        Err(_) => break connecting.await,
                    },
                }
            };
            // The steps it reported first.
            while let Ok(report) = stepped.try_recv() {
                (link.update(cx, |link, cx| link.report(attempt, report, cx))).ok();
            }
            (link.update(cx, |link, cx| link.ended(attempt, ended, cx))).ok();
        }));
    }

    /// A connect's sign-in, its prompts in `window`, one of the link's,
    /// reporting Needs sign-in to `on_state` while one waits.
    pub(crate) fn sign_in(
        &self,
        window: AnyWindowHandle,
        on_state: Arc<dyn Fn(PillState) + Send + Sync>,
        cx: &mut App,
    ) -> Option<fe_remote_client::SignIn> {
        let workbench = (self.windows.iter().chain(&self.sheets))
            .find(|(w, _)| *w == window)
            .map(|(_, workbench)| workbench.clone())?;
        let asker = crate::git_askpass::Asker::Ssh;
        let prompter = crate::git_askpass::prompter(asker, workbench, window, cx)?;
        Some(fe_remote_client::SignIn {
            helper: prompter.helper,
            dir: prompter.dir,
            answer: signing_in(prompter.answer, on_state),
        })
    }

    fn is_connected(&self) -> bool {
        matches!(self.state, PillState::Connected { .. })
    }

    /// What connect `attempt` told, if it's still the one running.
    fn report(&mut self, attempt: u64, report: Report, cx: &mut Context<Self>) {
        match report {
            Report::Pill(state) => self.step(attempt, state, cx),
            Report::Step(step) => {
                if attempt != self.attempt || !self.dialing {
                    return;
                }
                self.installs |= step.installs();
                self.connect_step = Some(step);
                cx.notify();
            }
            Report::SignInCancelled => {
                if attempt == self.attempt && self.dialing {
                    self.sign_in_cancelled = true;
                    cx.notify();
                }
            }
        }
    }

    /// A step of connect `attempt`, if it's still the one running.
    fn step(&mut self, attempt: u64, state: PillState, cx: &mut Context<Self>) {
        if attempt != self.attempt || !self.dialing {
            return;
        }
        let state = match (&mut self.reconnecting, state) {
            // A reconnect's connecting is still Reconnecting, its attempt
            // running; an install on the way shows (D § 4).
            (Some(reconnecting), PillState::Connecting) => {
                reconnecting.backoff.resume();
                reconnecting.next_in = Duration::ZERO;
                PillState::Reconnecting {
                    attempt: reconnecting.attempts,
                    next_in: Duration::ZERO,
                }
            }
            // A sign-in prompt waits for the user: the schedule waits with
            // it (D § 7).
            (Some(reconnecting), PillState::NeedsSignIn) => {
                reconnecting.backoff.pause();
                PillState::NeedsSignIn
            }
            (_, state) => state,
        };
        if self.state != state {
            self.note(format!("{state:?}"));
            self.wake();
            self.state = state;
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// Connect `attempt` ended: connected, or why not.
    fn ended(&mut self, attempt: u64, ended: Result<Connection, Failed>, cx: &mut Context<Self>) {
        if attempt != self.attempt || !self.dialing {
            match ended {
                // Cancelled meanwhile: the connection goes as it drops.
                Ok(connection) => {
                    cx.background_spawn(async move { connection.close() })
                        .detach();
                }
                // Its log, up to the cancel, is the link's last.
                Err(failed) if self.cancelled == Some(attempt) => {
                    self.log = failed.log;
                    self.wake();
                    cx.notify();
                }
                Err(_) => {}
            }
            return;
        }
        self.dialing = false;
        self.cancel = None;
        self.wake();
        match ended {
            Ok(connection) => self.connected(connection, cx),
            // An attempt to resume that failed: the next is scheduled.
            Err(failed) if self.reconnecting.is_some() => {
                let error = failed.error.to_string();
                self.log.push_str(&failed.log);
                self.note(&error);
                log::info!("can't reconnect to {} yet: {error}", self.host);
                self.schedule(cx);
            }
            Err(failed) => {
                let error = failed.error.to_string();
                self.log = failed.log;
                self.note(&error);
                log::warn!("can't connect to {}: {error}", self.host);
                self.failure = Some(failed.error);
                self.disconnected(cx);
                let title = tr!("workbench-remote-cant-connect", host = self.host_label());
                Workbench::notify(cx, log::Level::Error, title.to_string(), Some(error));
            }
        }
        cx.notify();
        cx.refresh_windows();
    }

    #[cfg(unix)]
    fn connected(&mut self, connection: Connection, cx: &mut Context<Self>) {
        use fe_remote_client::{Conn, RemoteHost};
        let session = connection.welcome().session;
        if self.reconnecting.is_some() && self.session != Some(session) {
            // The daemon has no such session: what it held there is gone,
            // and the window is disconnected until Reconnect starts afresh
            // (D § 7).
            cx.background_spawn(async move { connection.close() })
                .detach();
            self.note(verbatim!(
                "the session was gone: the host started a fresh one"
            ));
            self.gave_up(cx);
            return;
        }
        let reconnected = self.conn.is_some();
        self.reconnecting = None;
        self.session = Some(session);
        let (conn, fresh) = match self.conn.take() {
            // The reads waiting for the link run again on it.
            Some(conn) => {
                let resumed = conn.reconnected(connection);
                (conn, !resumed)
            }
            None => (Conn::new(connection), false),
        };
        self.pending.ready(RemoteHost::new(conn.clone()));
        // The connection's log has the connect's transcript from here.
        self.log.clear();
        let current = conn.current();
        if fresh {
            // What they held was the old session's.
            self.ports = None;
        }
        if self.ports.is_none() {
            self.ports = self.make_ports(conn.clone(), cx);
        }
        self.conn = Some(conn);
        self.state = PillState::Connected {
            rtt: None,
            ports: 0,
        };
        self.count_forwards();
        // The link dropping: tried again, resuming the session.
        let attempt = self.attempt;
        self._lost = current.map(|connection| {
            cx.spawn(async move |link, cx| {
                let lost = connection.mux().lost_async().await;
                drop(connection);
                (link.update(cx, |link, cx| {
                    if link.attempt == attempt && link.is_connected() {
                        link.note(format!(verbatim!("the link was lost: {:?}"), lost));
                        link.lost(cx);
                    }
                }))
                .ok();
            })
        });
        self._opens = self.conn.as_ref().and_then(|conn| {
            let connection = conn.current()?;
            Some(cx.spawn(async move |link, cx| {
                while let Some(request) = connection.next_open().await {
                    let taken = link.update(cx, |_, cx| {
                        let link = cx.entity();
                        let connection = Arc::downgrade(&connection);
                        cx.defer(move |cx| opens::serve(&link, connection, request, cx));
                    });
                    if taken.is_err() {
                        return;
                    }
                }
            }))
        });
        for then in std::mem::take(&mut self.on_connected) {
            cx.defer(then);
        }
        if reconnected {
            self.resolve_lost_toast(cx);
            self.back(fresh, cx);
        }
    }

    #[cfg(not(unix))]
    fn connected(&mut self, connection: Connection, _: &mut Context<Self>) {
        connection.close();
    }

    /// Forwards `remote.ports` over `conn` and offers the ports the
    /// session's programs listen on.
    #[cfg(unix)]
    fn make_ports(&self, conn: fe_remote_client::Conn, cx: &mut Context<Self>) -> Option<Ports> {
        use fe_remote_client::{Forwards, PortSpec, RemoteHost};
        let declared = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .map(|settings| settings.settings().remote.ports.clone())
            .unwrap_or_default();
        let configured: Vec<(u16, u16)> = (declared.iter())
            .filter_map(|port| port.resolve())
            .collect();
        let specs = (configured.iter())
            .map(|&(host, local)| PortSpec { host, local })
            .collect();
        let forwards = Arc::new(Forwards::new(conn.clone(), specs));
        for unbound in forwards.unbound() {
            log::warn!("can't forward port {}: {}", unbound.spec, unbound.error);
        }
        let reports = remote_ports::reports(move || RemoteHost::new(conn).listening_ports())
            .inspect_err(|error| log::warn!("can't watch the host's ports: {error}"))
            .ok()?;
        let forwarder = {
            let forwards = forwards.clone();
            Arc::new(move |host: u16, local: u16| {
                Ok(forwards.forward(PortSpec { host, local })?.local)
            })
        };
        let stopper = {
            let forwards = forwards.clone();
            Arc::new(move |port: u16| {
                forwards.stop(port);
            })
        };
        let (host, window) = (self.host_label(), self.first_window());
        let detected = cx.new(|cx| {
            let mut detected = RemotePorts::new(host, window, reports, forwarder, stopper, cx);
            detected.configure(configured);
            detected.already_forwarded(forwards.list().iter().map(|forward| forward.host_port));
            detected
        });
        let changed = cx.observe(&detected, |link, _, cx| {
            link.count_forwards();
            cx.notify();
        });
        Some(Ports {
            detected,
            forwards,
            _changed: changed,
        })
    }

    /// The pill counts the forwards while connected (`neon · 2`).
    #[cfg(unix)]
    fn count_forwards(&mut self) {
        let count = (self.ports.as_ref()).map_or(0, |open| open.forwards.list().len());
        if let PillState::Connected { ports, .. } = &mut self.state {
            *ports = count;
        }
    }

    /// The Ports tab's rows (design § 6): each forward, with the process
    /// the host heard on its port and where it came from, and the ports
    /// heard of that aren't forwarded; none with no connection.
    pub(crate) fn port_rows(&self, cx: &App) -> Vec<PortRow> {
        if let Some(rows) = &self.shown_ports {
            return rows.clone();
        }
        #[cfg(unix)]
        if let Some(open) = &self.ports {
            use crate::ports_panel::PortSource;
            use fe_remote_client::ForwardSource;
            let forwarded = (open.forwards.list().into_iter())
                .map(|forward| PortRow {
                    port: forward.host_port,
                    local: Some(forward.local.port()),
                    requested: forward.requested,
                    process: None,
                    pid: None,
                    source: match forward.source {
                        ForwardSource::Settings => PortSource::Settings,
                        ForwardSource::Added => PortSource::Added,
                    },
                })
                .collect();
            return open.detected.read(cx).rows(forwarded);
        }
        #[cfg(not(unix))]
        let _ = cx;
        Vec::new()
    }

    /// Forwards host `port` at `local` as the user asks (Forward a Port…,
    /// a row's Forward or Open in Browser), opening it in the browser
    /// once forwarded if `open`. False with no connection to forward it
    /// over.
    pub(crate) fn forward_port(
        &self,
        port: u16,
        local: u16,
        open: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(unix)]
        if let Some(ports) = &self.ports {
            (ports.detected).update(cx, |detected, cx| detected.add(port, local, open, cx));
            return true;
        }
        #[cfg(not(unix))]
        let _ = (port, local, open, cx);
        false
    }

    /// Stops forwarding host `port` (a row's Stop Forwarding).
    pub(crate) fn stop_port(&self, port: u16, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if let Some(ports) = &self.ports {
            (ports.detected).update(cx, |detected, cx| detected.stop_forwarding(port, cx));
        }
        #[cfg(not(unix))]
        let _ = (port, cx);
    }

    /// Declares the ports, each the host's and the local one it asks for,
    /// that a task or launch configuration starting says it listens on
    /// ([`RemotePorts::declare`]), until the run drops what this returns;
    /// nothing with no connection.
    #[cfg(unix)]
    pub(crate) fn declare_ports(
        &self,
        name: &str,
        ports: Vec<(u16, u16)>,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Subscription> {
        let open = self.ports.as_ref()?;
        Some((open.detected).update(cx, |detected, cx| detected.declare(name, ports, cx)))
    }

    /// The window the detected ports' toasts show in.
    #[cfg(unix)]
    fn first_window(&self) -> WeakEntity<Workbench> {
        (self.windows.first()).map_or_else(WeakEntity::new_invalid, |(_, w)| w.clone())
    }

    /// The windows changed: the toasts show in the first of them.
    fn windows_changed(&self, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if let Some(ports) = &self.ports {
            let window = self.first_window();
            (ports.detected).update(cx, |detected, _| detected.show_in(window));
        }
        #[cfg(not(unix))]
        let _ = cx;
    }

    /// The host ports forwarded now, and where here; `None` with no
    /// connection to forward them over.
    #[cfg(all(test, unix))]
    pub(crate) fn forwards(&self) -> Option<Vec<fe_remote_client::Forward>> {
        self.ports.as_ref().map(|ports| ports.forwards.list())
    }

    /// The link is back after a drop or a disconnect: each window checks
    /// its open files against the host, as on focus (D § 7, "On resume"),
    /// and, on a fresh session, whose watches the old one's were, lists
    /// its tree again.
    #[cfg(unix)]
    fn back(&self, fresh: bool, cx: &mut Context<Self>) {
        for (window, workbench) in self.windows.clone() {
            cx.defer(move |cx| {
                let Some(workbench) = workbench.upgrade() else {
                    return;
                };
                (window.update(cx, |_, window, cx| {
                    workbench.update(cx, |workbench, cx| {
                        if fresh {
                            (workbench.panel().clone()).update(cx, |panel, cx| panel.relist(cx));
                        }
                        workbench.check_open_files(window, cx);
                    })
                }))
                .ok();
            });
        }
    }

    /// The link dropped (EOF, or the heartbeat's missed pongs): every
    /// window on the host shows Reconnecting, and the link is tried again
    /// on the backoff's schedule, resuming the session, until its grace
    /// ends (D § 7). Calls wait for the next connection meanwhile, and
    /// typing never does.
    #[cfg(unix)]
    fn lost(&mut self, cx: &mut Context<Self>) {
        self._lost = None;
        self._opens = None;
        #[cfg(unix)]
        if let Some(connection) = self.conn.as_ref().and_then(|conn| conn.current()) {
            // Its log is what's wanted now: kept past the connection.
            let notes = std::mem::replace(&mut self.log, connection.log());
            self.log.push_str(&notes);
        }
        let grace = Duration::from_secs(u64::from(reconnect_grace(cx)) * 60);
        let now = cx.background_executor().now();
        let grace_over = cx.spawn(async move |link, cx| {
            cx.background_executor().timer(grace).await;
            (link.update(cx, |link, cx| {
                link.note(verbatim!("the session's grace ended"));
                link.gave_up(cx);
            }))
            .ok();
        });
        self.reconnecting = Some(Reconnecting {
            backoff: fe_remote_client::Backoff::new(now, grace),
            attempts: 0,
            next_in: Duration::ZERO,
            _timer: Task::ready(()),
            _grace: grace_over,
        });
        self.show_lost_toast(cx);
        self.schedule(cx);
    }

    /// Waits for the next attempt the backoff gives, Reconnecting showing
    /// it; with none left inside the grace, for the grace to end, which
    /// its own timer sees to.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(reconnecting) = &mut self.reconnecting else {
            return;
        };
        reconnecting.backoff.resume();
        let wait = match reconnecting.backoff.next_wait(now) {
            Some(wait) => {
                reconnecting.attempts += 1;
                reconnecting._timer = cx.spawn(async move |link, cx| {
                    cx.background_executor().timer(wait).await;
                    (link.update(cx, |link, cx| link.redial(cx))).ok();
                });
                wait
            }
            None => {
                reconnecting._timer = Task::ready(());
                reconnecting.backoff.left(now)
            }
        };
        reconnecting.next_in = wait;
        self.state = PillState::Reconnecting {
            attempt: reconnecting.attempts.max(1),
            next_in: wait,
        };
        cx.notify();
        cx.refresh_windows();
    }

    /// Makes the attempt due, resuming the session, with any sign-in
    /// prompt in a window on the host.
    fn redial(&mut self, cx: &mut Context<Self>) {
        if self.dialing {
            return;
        }
        let Some(reconnecting) = &mut self.reconnecting else {
            return;
        };
        reconnecting._timer = Task::ready(());
        reconnecting.next_in = Duration::ZERO;
        self.state = PillState::Reconnecting {
            attempt: reconnecting.attempts.max(1),
            next_in: Duration::ZERO,
        };
        // Each pty and where it has been read to: the host hangs up one
        // left out (D § 7).
        #[cfg(unix)]
        let streams =
            (self.pending.ready_host()).map_or_else(Vec::new, |host| host.resume_streams());
        #[cfg(not(unix))]
        let streams = Vec::new();
        let resume = (self.session).map(|session| fe_remote_proto::Resume { session, streams });
        // Sign In brings forward the window the prompt is in: one of the
        // link's windows, or of the Open Remote sheets using it.
        let users = || self.windows.iter().chain(&self.sheets);
        self.prompting = (self.prompting)
            .filter(|window| users().any(|(w, _)| w == window))
            .or_else(|| users().next().map(|(window, _)| *window));
        self.dial(resume, self.prompting, cx);
    }

    /// Reconnect Now: the attempt due runs at once, unless one is running.
    pub(crate) fn reconnect_now(&mut self, cx: &mut Context<Self>) {
        if let Some(reconnecting) = &mut self.reconnecting
            && !self.dialing
        {
            // Counted as the attempt it stands in for, if none was due.
            if reconnecting.next_in.is_zero() {
                reconnecting.attempts += 1;
            }
            self.redial(cx);
        }
    }

    /// The grace ended, or the daemon had no such session: Disconnected,
    /// with Reconnect to start a fresh session.
    #[cfg(unix)]
    fn gave_up(&mut self, cx: &mut Context<Self>) {
        self.attempt += 1;
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.disconnected(cx);
        let title = tr!("workbench-remote-gone", host = self.host_label());
        Workbench::notify(cx, log::Level::Warn, title.to_string(), None);
    }

    /// Shows that the link was lost, in the active window if it's one on
    /// the host, else in the host's first: one toast for every window,
    /// kept in the inbox until the link is back or given up.
    #[cfg(unix)]
    fn show_lost_toast(&mut self, cx: &mut Context<Self>) {
        self.resolve_lost_toast(cx);
        let active = cx.active_window();
        let workbench = (self.windows.iter())
            .find(|(window, _)| Some(*window) == active)
            .or_else(|| self.windows.first())
            .and_then(|(_, workbench)| workbench.upgrade());
        let Some(workbench) = workbench else {
            return;
        };
        let layer = workbench.read(cx).toasts.clone();
        let message = tr!("workbench-remote-lost", host = self.host_label());
        let toast = crate::workbench::toast::Toast::warning(message.to_string())
            .detail(tr!("workbench-remote-lost-detail").to_string());
        let id = layer.update(cx, |layer, cx| layer.push(toast, cx));
        self.lost_toast = Some((layer.downgrade(), id));
    }

    /// The link is back, or given up: the lost toast is dealt with.
    fn resolve_lost_toast(&mut self, cx: &mut Context<Self>) {
        if let Some((layer, id)) = self.lost_toast.take() {
            (layer.update(cx, |layer, cx| layer.dismiss(id, cx))).ok();
        }
    }

    /// No connection, and none being made: its windows' calls fail.
    fn disconnected(&mut self, cx: &mut Context<Self>) {
        let was_connected = self.is_connected();
        self.dialing = false;
        self.reconnecting = None;
        self.resolve_lost_toast(cx);
        self.wake();
        self.state = PillState::Disconnected;
        self._lost = None;
        self._opens = None;
        self.on_connected.clear();
        #[cfg(unix)]
        {
            self.ports = None;
            if let Some(conn) = &self.conn {
                // Its log, ssh's stderr and the bootstrap's, is what's
                // wanted now: keep it past the connection. A dropped
                // link's was kept as it dropped.
                if was_connected && let Some(connection) = conn.current() {
                    let kept = connection.log();
                    let notes = std::mem::replace(&mut self.log, kept);
                    self.log.push_str(&notes);
                }
                // Hang up first: a watch or forward holding the connection
                // would keep the mux, ssh and the session up.
                conn.shutdown();
                conn.disconnected();
            }
            self.pending.failed();
        }
        #[cfg(not(unix))]
        let _ = was_connected;
        cx.notify();
        cx.refresh_windows();
    }

    /// Stops the connect in progress, or hangs up.
    pub(crate) fn disconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
            self.cancelled = Some(self.attempt);
        }
        self.attempt += 1;
        self.note("disconnected");
        self.disconnected(cx);
    }

    /// Runs `then` once connected: at once if it is.
    fn when_connected(&mut self, then: impl FnOnce(&mut App) + 'static, cx: &mut Context<Self>) {
        if self.is_connected() {
            cx.defer(then);
        } else {
            self.on_connected.push(Box::new(then));
        }
    }

    /// The host's files, once connected.
    #[cfg(unix)]
    pub(crate) fn ready_host(&self) -> Option<fe_remote_client::RemoteHost> {
        self.is_connected()
            .then(|| self.pending.ready_host())
            .flatten()
    }
}

impl Drop for RemoteLink {
    /// A connect still going stops with the link.
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

/// The links, by host, while a window is on each.
#[derive(Default)]
struct Links(HashMap<HostId, Entity<RemoteLink>>);

impl Global for Links {}

/// Each remote window's pill, by its workbench.
#[derive(Default)]
struct Pills(HashMap<EntityId, Entity<RemotePill>>);

impl Global for Pills {}

/// `host`'s link, made for a window on `path` if there's none.
fn link_for(host: &HostId, path: &RemotePath, cx: &mut App) -> Entity<RemoteLink> {
    if let Some(link) = cx.default_global::<Links>().0.get(host) {
        return link.clone();
    }
    #[cfg(unix)]
    opens::init(cx);
    let link = cx.new(|_| RemoteLink::new(host.clone(), path.clone()));
    cx.default_global::<Links>()
        .0
        .insert(host.clone(), link.clone());
    link
}

/// `host`'s link, if a window is on it.
#[cfg(unix)]
pub(crate) fn link_of(host: &HostId, cx: &App) -> Option<Entity<RemoteLink>> {
    cx.try_global::<Links>()?.0.get(host).cloned()
}

/// Connects `host`'s link for the Open Remote sheet in `workbench`'s
/// `window`, a window not on the host, whose askpass takes ssh's prompts:
/// the link is made, naming `path` in the handshake, if no window is on
/// the host. A link connected or connecting already goes on as it is; one
/// waiting to reconnect tries now, resuming its session (D § 7).
#[cfg(any(unix, test))]
pub(crate) fn connect_for_sheet(
    host: &HostId,
    path: &RemotePath,
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    cx: &mut App,
) -> Entity<RemoteLink> {
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| {
        if !link.sheets.iter().any(|(w, _)| *w == window) {
            link.sheets.push((window, workbench));
        }
        match link.reconnecting.is_some() {
            true => link.reconnect_now(cx),
            false => link.connect(Some(window), cx),
        }
    });
    link
}

/// The Open Remote sheet in `window` is done with `link`. With `cancel`
/// (its Esc, Back or Cancel) the connect under way is cancelled, whoever
/// else uses the link, which stays for them. With no window on the host
/// and no other sheet using it, the connection is closed and the link
/// goes.
#[cfg(any(unix, test))]
pub(crate) fn leave_from_sheet(
    link: &Entity<RemoteLink>,
    window: AnyWindowHandle,
    cancel: bool,
    cx: &mut App,
) {
    let unused = link.update(cx, |link, cx| {
        link.sheets.retain(|(w, _)| *w != window);
        let unused = link.windows.is_empty() && link.sheets.is_empty();
        if unused || (cancel && link.dialing) {
            link.disconnect(cx);
        }
        unused
    });
    if unused {
        let host = link.read(cx).host.clone();
        let links = cx.default_global::<Links>();
        if links.0.get(&host) == Some(link) {
            links.0.remove(&host);
        }
    }
}

/// Opens the remote folder `location` from the Open Remote sheet in
/// `window`, on `link`, the sheet's, connected: the window on it comes up
/// if there's one, else a window opens on it through the app's opener,
/// joining the link with no second connect. The sheet then leaves the
/// link, which the window now holds. With `empty` (`window` has no folder
/// and no tabs), `window` closes once the remote window has opened or come
/// up, which takes its place: a window's hosts are fixed when it opens
/// ([`Workbench::is_remote`]), so an empty local window can't become the
/// remote one itself.
#[cfg(any(unix, test))]
pub(crate) fn open_from_sheet(
    location: ProjectLocation,
    link: &Entity<RemoteLink>,
    window: AnyWindowHandle,
    empty: bool,
    cx: &mut App,
) {
    let opened = match window_on(&location, cx) {
        Some(on) => {
            (on.update(cx, |_, window, _| window.activate_window())).ok();
            Some(on)
        }
        None => open_window(location, cx),
    };
    leave_from_sheet(link, window, false, cx);
    if empty && opened.is_some_and(|opened| AnyWindowHandle::from(opened) != window) {
        (window.update(cx, |_, window, _| window.remove_window())).ok();
    }
}

/// What debug adapters launch with in a window on `location`, over its host's
/// link (D § 5): `None` for a local location, or a remote one nothing has
/// made a link for, whose adapters are the app's. A link not connected
/// refuses the launch, so no adapter starts on this machine instead.
#[cfg(unix)]
pub(crate) fn adapter_launcher(
    location: &ProjectLocation,
    connect_timeout: Duration,
    cx: &App,
) -> Option<Arc<dyn fe_dap::AdapterLauncher>> {
    let ProjectLocation::Remote { host, .. } = location else {
        return None;
    };
    let link = link_of(host, cx)?;
    Some(match link.read(cx).ready_host() {
        Some(ready) => Arc::new(
            fe_remote_client::RemoteAdapterLauncher::new(ready)
                .with_connect_timeout(connect_timeout),
        ),
        None => Arc::new(NotConnected),
    })
}

/// The adapter launcher of a link that isn't connected.
#[cfg(unix)]
struct NotConnected;

#[cfg(unix)]
impl fe_dap::AdapterLauncher for NotConnected {
    fn launch(
        &self,
        _: &fe_dap::AdapterSpec,
        _: &Path,
        _: &fe_dap::LaunchCancel,
    ) -> std::io::Result<fe_dap::AdapterIo> {
        Err(fe_remote_client::LinkError::Disconnected.into())
    }
}

/// The hosts a window on the remote `location` works through: the window's
/// own, over its host's link, which every window on it shares. Local hosts
/// for a local one.
pub fn remote_hosts(location: &ProjectLocation, cx: &mut App) -> HostSet {
    match location {
        ProjectLocation::Remote { host, path } => {
            link_for(host, path, cx).update(cx, |link, _| link.hosts())
        }
        ProjectLocation::Local(_) => crate::local_hosts(),
    }
}

/// Starts connecting the link of the remote `location`'s host, with no
/// window to ask sign-ins in: for tests, which connect before a window's
/// background reads, run on the test thread, would wait on it.
#[cfg(all(test, unix))]
pub(crate) fn connect_remote(location: &ProjectLocation, cx: &mut App) -> Entity<RemoteLink> {
    let ProjectLocation::Remote { host, path } = location else {
        panic!("{location} isn't remote");
    };
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| link.connect(None, cx));
    link
}

/// Joins `workbench`, a window on a remote location in `window`, to its
/// host's link: the pill shows in its title bar, its location goes in Open
/// Recent and its saved layout, and the link connects if it hasn't, with
/// ssh's prompts here. Once the host answers, a root that's a file opens
/// in a window on a folder instead. The link lets its connection go as
/// its last window goes. Nothing for a local window.
pub fn attach_remote(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    let Some(ProjectLocation::Remote { host, path }) = workbench.read(cx).location().cloned()
    else {
        return;
    };
    let location = ProjectLocation::Remote {
        host: host.clone(),
        path: path.clone(),
    };
    let link = link_for(&host, &path, cx);
    let handle = window.window_handle();
    let weak = workbench.downgrade();
    let id = workbench.entity_id();
    let pill = cx.new(|cx| RemotePill::new(link.clone(), weak.clone(), cx));
    cx.default_global::<Pills>().0.insert(id, pill.clone());
    // Where no unified title bar draws it (Linux), the row with the menu
    // bar does.
    let drawn = (pill.downgrade(), weak.clone());
    kiln_shell::window_frame::set_top_row_leading(
        window,
        Some(Rc::new(move |_, cx| {
            use gpui::{IntoElement as _, ParentElement as _, Styled as _};
            let (pill, workbench) = &drawn;
            let unified = workbench
                .upgrade()
                .is_some_and(|w| w.read(cx).own_title_bar);
            match pill.upgrade().filter(|_| !unified) {
                Some(pill) => gpui::div().pl_2().child(pill).into_any_element(),
                None => gpui::Empty.into_any_element(),
            }
        })),
        cx,
    );
    workbench.update(cx, |workbench, cx| {
        workbench.record_remote_root(cx);
        workbench.add_ports_tab(link.clone(), window, cx);
    });
    crate::workbench::recent_picker::record_location(location.clone(), cx);
    let released = link.downgrade();
    cx.observe_release(workbench, move |_, cx| {
        cx.default_global::<Pills>().0.remove(&id);
        let Some(link) = released.upgrade() else {
            return;
        };
        // The host's last tabs go with its last window: what waits on them
        // is told while there's still a connection.
        #[cfg(unix)]
        {
            let link = link.read(cx);
            if link.windows.iter().all(|(w, _)| *w == handle) {
                let host = link.host.clone();
                opens::host_closed(&host, cx);
            }
        }
        let last = link.update(cx, |link, cx| {
            link.windows.retain(|(w, _)| *w != handle);
            // An Open Remote sheet using it keeps it.
            if link.windows.is_empty() && link.sheets.is_empty() {
                link.disconnect(cx);
                return true;
            }
            link.windows_changed(cx);
            false
        });
        if last {
            let host = link.read(cx).host.clone();
            let links = cx.default_global::<Links>();
            if links.0.get(&host) == Some(&link) {
                links.0.remove(&host);
            }
        }
    })
    .detach();
    link.update(cx, |link, cx| {
        link.windows.push((handle, weak.clone()));
        link.windows_changed(cx);
        if link.fresh {
            link.connect(Some(handle), cx);
        }
        let check = location.clone();
        link.when_connected(move |cx| check_root(weak, handle, check, cx), cx);
    });
}

/// [`opens::told`].
#[cfg(all(test, unix))]
pub(crate) fn opens_told(cx: &App) -> bool {
    opens::told(cx)
}

/// [`opens::serve`], for a test that takes the request itself.
#[cfg(all(test, unix))]
pub(crate) fn serve_open(
    link: &Entity<RemoteLink>,
    connection: std::sync::Weak<Connection>,
    request: fe_remote_client::OpenRequest,
    cx: &mut App,
) {
    opens::serve(link, connection, request, cx);
}

/// The pill entity of `workbench`'s window, if it's remote.
pub(crate) fn pill_entity(workbench: EntityId, cx: &App) -> Option<Entity<RemotePill>> {
    cx.try_global::<Pills>()?.0.get(&workbench).cloned()
}

/// Puts the link of the remote `location`'s host in `state` without
/// connecting it, for a window that shows it: the screenshots' pills. Its
/// windows' calls fail at once, nothing being connected.
#[doc(hidden)]
pub fn show_remote_state(location: &ProjectLocation, state: PillState, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| {
        link.fresh = false;
        #[cfg(unix)]
        link.pending.failed();
        link.set_state(state, cx);
    });
}

/// Gives the Ports tab of each window on the remote `location`'s host
/// `rows` in place of its connection's: the screenshots'.
#[doc(hidden)]
pub fn show_remote_ports(location: &ProjectLocation, rows: Vec<PortRow>, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| {
        link.shown_ports = Some(rows);
        cx.notify();
    });
}

/// Opens the remote `location`: see the module docs. A location some
/// window is on brings it up.
pub fn open_remote(location: ProjectLocation, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = &location else {
        return;
    };
    if let Some(window) = window_on(&location, cx) {
        window
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        return;
    }
    if !cfg!(unix) {
        cant_open(
            &location,
            tr!("workbench-remote-unsupported").to_string(),
            cx,
        );
        return;
    }
    #[cfg(unix)]
    if let Some(remote) = link_of(host, cx).and_then(|link| link.read(cx).ready_host()) {
        // Connected: a file is known before a window opens.
        let at = root_path(path);
        let stat = cx.background_spawn(async move {
            use fe_host::FsHost as _;
            remote.stat(&at)
        });
        let location = location.clone();
        cx.spawn(async move |cx| {
            let file = matches!(stat.await, Ok(Some(stat)) if stat.kind == fe_host::FileKind::File);
            cx.update(|cx| match file {
                true => open_file(&location, None, cx),
                // Another open of it may have got there while this one
                // asked: its window, then.
                false => match window_on(&location, cx) {
                    Some(window) => {
                        drop(window.update(cx, |_, window, _| window.activate_window()))
                    }
                    None => drop(open_window(location, cx)),
                },
            });
        })
        .detach();
        return;
    }
    let _ = (host, path);
    open_window(location, cx);
}

/// Opens a window on `location` through the app's opener.
fn open_window(location: ProjectLocation, cx: &mut App) -> Option<WindowHandle<Workbench>> {
    let Some(OpenerGlobal(open)) = cx.try_global::<OpenerGlobal>() else {
        cant_open(&location, tr!("workbench-remote-no-opener").to_string(), cx);
        return None;
    };
    let window = open.clone()(location, cx)?;
    window
        .update(cx, |_, window, _| window.activate_window())
        .ok();
    Some(window)
}

/// Says `location` can't be opened, and why.
fn cant_open(location: &ProjectLocation, why: String, cx: &mut App) {
    let path = location.to_string();
    log::error!("cannot open {path}: {why}");
    let title = tr!("workbench-project-cant-open-folder", path = &path);
    Workbench::notify(cx, log::Level::Error, title.to_string(), Some(why));
}

/// The window on `location`, if one is.
fn window_on(location: &ProjectLocation, cx: &App) -> Option<WindowHandle<Workbench>> {
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .find(|window| {
            window
                .read(cx)
                .is_ok_and(|workbench| workbench.location() == Some(location))
        })
}

/// Once its host has answered, a window rooted at a file opens it where a
/// file goes ([`open_file`]) and closes.
#[cfg(unix)]
fn check_root(
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    location: ProjectLocation,
    cx: &mut App,
) {
    let ProjectLocation::Remote { host, path } = &location else {
        return;
    };
    let Some(remote) = link_of(host, cx).and_then(|link| link.read(cx).ready_host()) else {
        return;
    };
    let at = root_path(path);
    let stat = cx.background_spawn(async move {
        use fe_host::FsHost as _;
        remote.stat(&at)
    });
    cx.spawn(async move |cx| {
        let Ok(Some(stat)) = stat.await else {
            return;
        };
        if stat.kind != fe_host::FileKind::File {
            return;
        }
        cx.update(|cx| {
            let (Some(_), Some(window)) = (workbench.upgrade(), window.downcast()) else {
                return;
            };
            settle_file_window(&location, window, cx);
        });
    })
    .detach();
}

/// `window`'s location, `location`, is a file: it opens in the window on
/// a folder above it, if there's one other than `window`, and `window`
/// goes, unless something was opened or typed in it while it connected.
/// Otherwise, or if something was, `window` is re-rooted at the file's
/// folder, a window on that folder from then on, and the file opens there
/// if it hasn't elsewhere.
#[cfg(unix)]
fn settle_file_window(location: &ProjectLocation, window: WindowHandle<Workbench>, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let Some(folder) = path.parent() else {
        return;
    };
    let untouched =
        kiln_shell::close::window_items(window.into(), cx).is_none_or(|items| items.is_empty());
    let above = folder_window_above(location, Some(window), cx);
    if let Some(above) = above {
        open_in(above, location, cx);
        if untouched {
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
            return;
        }
    }
    let folder = ProjectLocation::Remote {
        host: host.clone(),
        path: folder,
    };
    window
        .update(cx, |workbench, window, cx| {
            workbench.set_remote_root(folder, window, cx)
        })
        .ok();
    if above.is_none() {
        open_in(window, location, cx);
    }
}

#[cfg(not(unix))]
fn check_root(_: WeakEntity<Workbench>, _: AnyWindowHandle, _: ProjectLocation, _: &mut App) {}

/// Opens the remote file at `location` in the window on the nearest folder
/// above it on its host, other than `besides`, or else in a new window on
/// its folder.
#[cfg(unix)]
fn open_file(location: &ProjectLocation, besides: Option<WindowHandle<Workbench>>, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let window = match folder_window_above(location, besides, cx) {
        Some(window) => Some(window),
        None => {
            let Some(folder) = path.parent() else {
                return;
            };
            open_window(
                ProjectLocation::Remote {
                    host: host.clone(),
                    path: folder,
                },
                cx,
            )
        }
    };
    if let Some(window) = window {
        open_in(window, location, cx);
    }
}

/// The window on the nearest folder above the remote file at `location`,
/// on its host, other than `besides`: a window on a folder, never one on a
/// location that may itself be a file, as `besides` is.
#[cfg(unix)]
fn folder_window_above(
    location: &ProjectLocation,
    besides: Option<WindowHandle<Workbench>>,
    cx: &App,
) -> Option<WindowHandle<Workbench>> {
    let ProjectLocation::Remote { host, path } = location else {
        return None;
    };
    let file = root_path(path);
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter(|window| Some(*window) != besides)
        .filter_map(|window| {
            let root = match window.read(cx).ok()?.location()? {
                ProjectLocation::Remote { host: on, path } if on == host => root_path(path),
                _ => return None,
            };
            (file.starts_with(&root) && root != file).then_some((root, window))
        })
        .max_by_key(|(root, _)| root.components().count())
        .map(|(_, window)| window)
}

/// Opens the remote file at `location` in `window`, brought up.
#[cfg(unix)]
fn open_in(window: WindowHandle<Workbench>, location: &ProjectLocation, cx: &mut App) {
    let ProjectLocation::Remote { path, .. } = location else {
        return;
    };
    let file = root_path(path);
    window
        .update(cx, |workbench, window, cx| {
            window.activate_window();
            workbench.open_document(file, window, cx)
        })
        .ok();
}

/// Runs the pill's menu item `action` for `link`, from `workbench`'s
/// `window`.
pub(crate) fn run_action(
    link: &Entity<RemoteLink>,
    action: PillAction,
    workbench: WeakEntity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) {
    match action {
        PillAction::Cancel | PillAction::Disconnect => {
            link.update(cx, |link, cx| link.disconnect(cx));
        }
        PillAction::ReconnectNow => link.update(cx, |link, cx| link.reconnect_now(cx)),
        PillAction::Reconnect => {
            let handle = window.window_handle();
            link.update(cx, |link, cx| link.connect(Some(handle), cx));
            if let Some(workbench) = workbench.upgrade()
                && let Some(location) = workbench.read(cx).location().cloned()
            {
                let weak = workbench.downgrade();
                link.update(cx, |link, cx| {
                    link.when_connected(move |cx| check_root(weak, handle, location, cx), cx)
                });
            }
        }
        PillAction::ShowLog => {
            let (host, log, following) = link.update(cx, |link, _| {
                // While a connect runs the tab follows it.
                let following = link.dialing.then(|| link.follow());
                (link.host_label(), link.log(), following)
            });
            if let Some(workbench) = workbench.upgrade() {
                let editor = workbench.update(cx, |workbench, cx| {
                    show_log(workbench, &host, &log, window, cx)
                });
                if let Some(woken) = following {
                    follow_log(link.downgrade(), editor.downgrade(), woken, cx);
                }
            }
        }
        PillAction::CloseWindow => close_window(window, cx),
        PillAction::SignIn => {
            if let Some(prompting) = link.read(cx).prompting {
                prompting
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        }
        PillAction::ForwardedPorts(_) => {
            if let Some(workbench) = workbench.upgrade() {
                workbench.update(cx, |workbench, cx| workbench.show_ports(window, cx));
            }
        }
    }
}

/// Closes `window` as `window.close` does (⌘⇧W), through the app's close
/// handlers, which ask about its unsaved items first.
fn close_window(window: &mut Window, cx: &mut App) {
    let invocation = fe_command::Invocation::of(CLOSE_WINDOW).expect("a valid command ID");
    if let Err(error) = kiln::platform::command_actions::dispatch_invocation(invocation, window, cx)
    {
        log::warn!("{error}");
    }
}

/// kiln-platform's Close Window.
const CLOSE_WINDOW: &str = verbatim!("window.close");

/// What a connection log's tab's icon is a file's of that name's.
const LOG_ICON_BY: &str = "connection.log";

/// Why `tenmoku --wait` refuses `target`, a remote location: its tab's
/// close can't be waited on until a remote file opens in a tab of its own
/// (T2260).
pub fn remote_wait_refusal(target: &str) -> gpui::SharedString {
    tr!("workbench-remote-wait", target = target)
}

/// Opens `log`, `host`'s connection log, in a read-only tab, focused, as
/// a plugin's log opens (`plugin_log.rs`).
fn show_log(
    workbench: &mut Workbench,
    host: &str,
    log: &str,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Entity<fe_gpui::EditorView> {
    use gpui::Focusable as _;
    let model = fe_editor::EditorModel::new(fe_buffer::Buffer::from_file_contents(log), None);
    let title = tr!("workbench-remote-log-title", host = host);
    let editor = workbench.pane().update(cx, |pane, cx| {
        let editor = pane.new_editor(model, cx);
        editor.update(cx, |editor, cx| {
            editor.set_read_only(true, cx);
            editor.set_tab_title(title, LOG_ICON_BY, cx);
        });
        pane.add_item(Box::new(editor.clone()), cx);
        editor
    });
    window.focus(&editor.focus_handle(cx), cx);
    editor
}

/// Wakes the tabs following a link's log, dropping those that have gone.
fn wake_all(followers: &Mutex<Vec<async_channel::Sender<()>>>) {
    (followers.lock().unwrap_or_else(PoisonError::into_inner))
        .retain(|follower| follower.try_send(()).is_ok() || !follower.is_closed());
}

/// Keeps `editor`, a connection log's tab, at the link's log as `woken`
/// wakes: with each line of the connect and at its end, until the tab has
/// gone.
fn follow_log(
    link: WeakEntity<RemoteLink>,
    editor: WeakEntity<fe_gpui::EditorView>,
    woken: async_channel::Receiver<()>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        while woken.recv().await.is_ok() {
            let more = cx.update(|cx| {
                let link = link.upgrade()?;
                let editor = editor.upgrade()?;
                let text = link.read(cx).log();
                editor.update(cx, |editor, _| {
                    let model = editor.model_mut();
                    model.sync_display();
                    let mut buffer = model.buffer_mut();
                    if buffer.text().to_string() != text {
                        let end = buffer.len();
                        buffer.edit([(0..end, text.as_str())], fe_buffer::Origin::User);
                        buffer.did_save();
                    }
                });
                cx.notify(editor.entity_id());
                Some(())
            });
            if more.is_none() {
                return;
            }
        }
    })
    .detach();
}

/// `answer`, which asks in a window, reporting Needs sign-in to `on_state`
/// while it waits and Connecting once it's answered, for every window on
/// the host (design § 4). The connect's own askpass reports `SigningIn`
/// too, but nothing once it's answered.
pub(crate) fn signing_in(
    answer: crate::git_askpass::Answer,
    on_state: Arc<dyn Fn(PillState) + Send + Sync>,
) -> crate::git_askpass::Answer {
    Arc::new(move |request, withdrawn| {
        on_state(PillState::NeedsSignIn);
        let answered = answer(request, withdrawn);
        if answered.is_some() {
            on_state(PillState::Connecting);
        }
        answered
    })
}

/// `remote.reconnect_grace` from user settings, in minutes: its default
/// without them.
fn reconnect_grace(cx: &App) -> u32 {
    (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>()).map_or_else(
        || fe_config::remote_settings::RemoteSettings::default().reconnect_grace,
        |settings| settings.settings().remote.reconnect_grace,
    )
}

/// The Connector's mux config for a connect whose window keeps trying for
/// `reconnect_grace` minutes: the server keeps the session as long.
#[cfg_attr(not(unix), allow(dead_code))]
fn connect_config(reconnect_grace: u32) -> fe_remote_proto::Config {
    fe_remote_proto::Config {
        reconnect_grace: Some(reconnect_grace),
        ..fe_remote_proto::Config::default()
    }
}

/// The system ssh's connect ([`Dial`]): `ssh -T` to the host, the server
/// installed from `remote.dev_server` or the release download (D § 1,
/// § 4), sign-in prompts in the window's askpass.
pub fn ssh_dialer() -> Dialer {
    Arc::new(ssh_dial)
}

#[cfg(unix)]
fn ssh_dial(dial: Dial) -> Result<Connection, Failed> {
    use fe_remote_client::{ConnectError, Connector, Download, ServerSource, SignIn, SshTransport};
    use fe_remote_proto::{BUILD, Location, PathBytes};

    let host = dial.host.destination();
    // ssh takes a port only in its URI form.
    let destination = match dial.host.port() {
        Some(_) => format!("{}{host}", fe_host::SSH_SCHEME),
        None => host.clone(),
    };
    let ssh = SshTransport::new(destination).map_err(|error| Failed {
        error: ConnectError::Spawn {
            what: format!(verbatim!("ssh {}"), host),
            error,
        },
        log: String::new(),
    })?;
    let cache = fe_config::paths::app_paths()
        .cache_dir()
        .map_or_else(std::env::temp_dir, Path::to_path_buf);
    let (on_state, on_step) = (dial.on_state.clone(), dial.on_step.clone());
    let download = Download::new(BUILD, cache);
    let version = download.version().to_owned();
    let release = download.release_until(dial.cancel.clone(), move |asset, fetching| {
        let percent = match fetching {
            fe_remote_client::Fetching::Downloading { received, total } => {
                percent(*received, *total)
            }
            fe_remote_client::Fetching::Verifying => None,
        };
        on_step(ConnectStep::Fetching {
            version: version.clone(),
            asset,
            fetching: fetching.clone(),
        });
        on_state(PillState::Installing { percent });
    });
    let (on_state, on_step) = (dial.on_state.clone(), dial.on_step.clone());
    let connector = Connector {
        transport: Arc::new(ssh),
        host: host.clone(),
        location: Location {
            destination: host,
            path: PathBytes(dial.path.as_bytes().to_vec()),
        },
        source: ServerSource::for_build(BUILD, dial.dev_server, release),
        mux: connect_config(dial.reconnect_grace),
        // The window's prompt, through the connect's askpass, which
        // reports SigningIn while it waits. Without one, a prompt is
        // cancelled.
        sign_in: dial.sign_in.unwrap_or_else(|| SignIn {
            helper: vec!["false".into()],
            dir: std::env::temp_dir(),
            answer: Arc::new(|_, _| None),
        }),
    };
    connector.connect_resuming(dial.resume, &dial.cancel, dial.log.clone(), move |state| {
        on_step(ConnectStep::State(state.clone()));
        if let Some(state) = pill_state_of(state) {
            on_state(state);
        }
    })
}

#[cfg(not(unix))]
fn ssh_dial(dial: Dial) -> Result<Connection, Failed> {
    Err(Failed {
        error: fe_remote_client::ConnectError::Spawn {
            what: format!(verbatim!("ssh {}"), dial.host),
            error: std::io::ErrorKind::Unsupported.into(),
        },
        log: String::new(),
    })
}

/// A remote terminal's `tenmoku file.rs` (D § 6; phase 7): the host's
/// requests to open files, which each link takes from its connection.
///
/// The files open in the window the terminal says it's in, if that's one of
/// the link's, else in the link's window on the nearest folder above them,
/// else in any of its windows; never in a window on another host. A folder
/// opens in a window of its own, as `tenmoku ssh://` of it does. A request
/// is answered once its files have opened or, with `--wait`, once none has
/// a tab in any window on its host, by its path or by another the host
/// resolves to the same file, as a local `--wait` is (fastedit's `wait.rs`):
/// a file that fails to open has none. A command interrupted, or whose link
/// is lost, is forgotten whatever it's waiting for, its tabs staying.
#[cfg(unix)]
mod opens {
    use std::{
        cell::RefCell,
        collections::BTreeSet,
        future::poll_fn,
        path::{Path, PathBuf},
        rc::Rc,
        sync::{Arc, Weak},
        task::Poll,
    };

    use fe_host::{HostId, ProjectLocation, RemotePath};
    use fe_remote_client::{Connection, OpenFile, OpenRequest, Refusal};
    use fe_remote_proto::OPEN_REQUESTS;
    use futures::future::select;
    use gpui::{App, AsyncApp, Entity, Global, Task, WindowHandle};

    use super::{RemoteLink, folder_window_above, open_remote};
    use crate::{Pane, Workbench};

    /// A request, and its part of its link's [`OPEN_REQUESTS`].
    struct Held {
        request: OpenRequest,
        _slot: Rc<()>,
    }

    /// Emptied to be answered, or once the command has gone.
    type HeldCell = Rc<RefCell<Option<Held>>>;

    /// A request not yet answered.
    struct Open {
        id: u64,
        host: HostId,
        /// Weak, for the link must be able to go.
        connection: Weak<Connection>,
        /// Answer it once `files` have closed.
        wait: bool,
        files: Vec<PathBuf>,
        /// `files` have all landed, or failed to: until then, one with no
        /// tab just hasn't got it yet.
        landed: bool,
        /// The files the host says `files` are, once it has.
        identities: Option<Vec<PathBuf>>,
        /// The tabs the host was last asked about, none of them at any of
        /// `files`.
        aliases: Option<Aliases>,
        held: HeldCell,
        /// Opens the files, and forgets the request once its command has
        /// gone.
        _task: Task<()>,
    }

    /// Whether any of `tabs` is an alias of a request's file: `None` until
    /// the host says.
    struct Aliases {
        tabs: BTreeSet<PathBuf>,
        any: Option<bool>,
        _asking: Task<()>,
    }

    #[derive(Default)]
    struct Opens {
        opens: Vec<Open>,
        next_id: u64,
        /// A look at the tabs is due once the moment's effects are over.
        looking: bool,
    }

    impl Global for Opens {}

    impl Opens {
        fn get(&mut self, id: u64) -> Option<&mut Open> {
            self.opens.iter_mut().find(|open| open.id == id)
        }

        fn remove(&mut self, id: u64) -> Option<Open> {
            let ix = self.opens.iter().position(|open| open.id == id)?;
            Some(self.opens.remove(ix))
        }
    }

    /// Starts hearing what can end a wait, once, before the first remote
    /// window opens.
    pub(super) fn init(cx: &mut App) {
        if cx.has_global::<Opens>() {
            return;
        }
        cx.set_global(Opens::default());
        cx.observe_new(|_: &mut Pane, _, cx| {
            cx.observe_self(|_, cx| look_soon(cx)).detach();
            // Close Pane says nothing else.
            cx.on_release(|_, cx| look_soon(cx)).detach();
        })
        .detach();
        cx.on_window_closed(|cx, _| look_soon(cx)).detach();
        cx.on_app_quit(|cx| {
            for open in std::mem::take(&mut cx.global_mut::<Opens>().opens) {
                open.done();
            }
            async {}
        })
        .detach();
    }

    /// The last window on `host` has closed, its link about to: nothing
    /// asked of it is open, or will be.
    pub(super) fn host_closed(host: &HostId, cx: &mut App) {
        let over: Vec<Open> = (cx.global_mut::<Opens>().opens)
            .extract_if(.., |open| open.host == *host)
            .collect();
        over.into_iter().for_each(Open::done);
    }

    impl Open {
        fn done(self) {
            if let Some(held) = self.held.take() {
                held.request.done();
            }
        }
    }

    /// Ends once the command has gone.
    async fn gone(held: HeldCell) {
        poll_fn(|task| match held.borrow_mut().as_mut() {
            Some(held) => held.request.poll_gone(task),
            None => Poll::Ready(()),
        })
        .await;
    }

    /// Opens what `request`, from `link`'s host, asks to.
    pub(super) fn serve(
        link: &Entity<RemoteLink>,
        connection: Weak<Connection>,
        mut request: OpenRequest,
        cx: &mut App,
    ) {
        let (slot, host) = {
            let link = link.read(cx);
            // One count is the link's own.
            let free = Rc::strong_count(&link.opening) <= OPEN_REQUESTS;
            (free.then(|| link.opening.clone()), link.host.clone())
        };
        let Some(slot) = slot else {
            return request.refuse(Refusal::TooMany);
        };
        let Some(window) = owner(link, &request, cx) else {
            return request.refuse(Refusal::NoWindow);
        };
        (window.update(cx, |_, window, _| window.activate_window())).ok();
        let asked = std::mem::take(&mut request.files);
        let files: Vec<PathBuf> = (asked.iter())
            .filter(|file| !file.folder)
            .map(|file| file.path.clone())
            .collect();
        let wait = request.wait && !files.is_empty();
        let held = Rc::new(RefCell::new(Some(Held {
            request,
            _slot: slot,
        })));
        let opens = cx.global_mut::<Opens>();
        let id = opens.next_id;
        opens.next_id += 1;
        let gone = gone(held.clone());
        // One task drives both, `gone` polled first: nothing more is opened
        // once the command is known to have gone, even before the first.
        // It may go while its files are opening: one can wait on a save, or
        // a pipe.
        let task = {
            let (connection, host) = (connection.clone(), host.clone());
            cx.spawn(async move |cx| {
                let opening = async {
                    // One after another, so their tabs are in order.
                    for file in asked {
                        if file.folder {
                            cx.update(|cx| open_folder(&host, &file.path, cx));
                        } else {
                            open(window, &file, cx).await;
                        }
                    }
                    let Some(files) = cx.update(|cx| landed(id, cx)) else {
                        return;
                    };
                    let identities = identities(&connection, files).await;
                    cx.update(|cx| {
                        if let Some(open) = cx.global_mut::<Opens>().get(id) {
                            open.identities = Some(identities);
                            look_soon(cx);
                        }
                    });
                    // The command may still go.
                    std::future::pending::<()>().await;
                };
                select(std::pin::pin!(gone), std::pin::pin!(opening)).await;
                cx.update(|cx| drop(cx.global_mut::<Opens>().remove(id)));
            })
        };
        cx.global_mut::<Opens>().opens.push(Open {
            id,
            host,
            connection,
            wait,
            files,
            landed: false,
            identities: None,
            aliases: None,
            held,
            _task: task,
        });
    }

    /// Request `id`'s files have landed: it's answered unless it waits,
    /// and then gives what it waits on.
    fn landed(id: u64, cx: &mut App) -> Option<Vec<PathBuf>> {
        let opens = cx.global_mut::<Opens>();
        let open = opens.get(id)?;
        open.landed = true;
        if !open.wait {
            opens.remove(id)?.done();
            return None;
        }
        let files = open.files.clone();
        look_soon(cx);
        Some(files)
    }

    /// The files the host says `paths` are, those it can.
    async fn identities(
        connection: &Weak<Connection>,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> Vec<PathBuf> {
        let mut identities = Vec::new();
        for path in paths {
            let Some(asked) = connection.upgrade().map(|c| c.file_identity(&path)) else {
                break;
            };
            identities.extend(asked.await);
        }
        identities
    }

    /// The window `request` is for; see the module docs.
    fn owner(
        link: &Entity<RemoteLink>,
        request: &OpenRequest,
        cx: &App,
    ) -> Option<WindowHandle<Workbench>> {
        let of_link = link.read(cx);
        let windows = || {
            (of_link.windows.iter()).filter_map(|(window, workbench)| {
                Some((window.downcast::<Workbench>()?, workbench.upgrade()?))
            })
        };
        let named = request.window.and_then(|id| {
            let (_, host) = of_link.given.iter().find(|(given, _)| *given == id)?;
            let host = host.upgrade()?;
            windows().find(|(_, workbench)| {
                let pty = Arc::as_ptr(&workbench.read(cx).hosts.pty);
                std::ptr::addr_eq(pty, Arc::as_ptr(&host))
            })
        });
        if let Some((window, _)) = named {
            return Some(window);
        }
        let above = (request.files.first())
            .and_then(|file| location(&of_link.host, &file.path))
            .and_then(|file| folder_window_above(&file, None, cx));
        above.or_else(|| Some(windows().next()?.0))
    }

    fn location(host: &HostId, path: &Path) -> Option<ProjectLocation> {
        use std::os::unix::ffi::OsStrExt as _;
        Some(ProjectLocation::Remote {
            host: host.clone(),
            path: RemotePath::new(path.as_os_str().as_bytes())?,
        })
    }

    fn open_folder(host: &HostId, path: &Path, cx: &mut App) {
        if let Some(folder) = location(host, path) {
            open_remote(folder, cx);
        }
    }

    /// Opens `file` in `window`, at its place, until it's in its tab or has
    /// failed to open, or the window has closed.
    async fn open(window: WindowHandle<Workbench>, file: &OpenFile, cx: &mut AsyncApp) {
        let (path, line, column) = (file.path.clone(), file.line, file.column);
        let landing = window.update(cx, |workbench, window, cx| {
            workbench.open_document_at(path, line, column, window, cx)
        });
        if let Ok(landing) = landing {
            cx.update(|cx| while_open(window, landing, cx)).await;
        }
    }

    /// `task`, given up on if `window` closes first: what's opening in a
    /// window waits on its panes, and hears nothing more from them once it
    /// has gone.
    fn while_open(window: WindowHandle<Workbench>, task: Task<()>, cx: &mut App) -> Task<()> {
        let id = window.window_id();
        let (close, closed) = async_channel::bounded::<()>(1);
        let closing = cx.on_window_closed(move |_, gone| {
            if gone == id {
                close.try_send(()).ok();
            }
        });
        cx.spawn(async move |_| {
            let _closing = closing;
            select(task, std::pin::pin!(closed.recv())).await;
        })
    }

    /// Has the tabs looked at once the moment's effects are over: a tab
    /// moving between panes leaves one before it reaches the other.
    fn look_soon(cx: &mut App) {
        // Read-only at first: this runs whenever any pane changes.
        let opens = cx.global::<Opens>();
        if opens.opens.is_empty() || opens.looking {
            return;
        }
        cx.global_mut::<Opens>().looking = true;
        cx.defer(|cx| {
            cx.global_mut::<Opens>().looking = false;
            look(cx);
        });
    }

    /// Answers each wait whose files have no tab left.
    fn look(cx: &mut App) {
        let shown = open_tabs(cx);
        let mut ask = Vec::new();
        let over: Vec<Open> = (cx.global_mut::<Opens>().opens)
            .extract_if(.., |open| {
                if !open.wait || !open.landed {
                    return false;
                }
                let tabs: BTreeSet<PathBuf> = (shown.iter())
                    .filter(|(host, _)| *host == open.host)
                    .map(|(_, tab)| tab.clone())
                    .collect();
                // The paths alone first: this runs whenever a pane changes.
                if tabs.is_empty() || open.files.iter().any(|file| tabs.contains(file)) {
                    return tabs.is_empty();
                }
                match &open.aliases {
                    Some(asked) if asked.tabs == tabs => asked.any == Some(false),
                    _ => {
                        if open.identities.is_some() {
                            ask.push((open.id, tabs));
                        }
                        false
                    }
                }
            })
            .collect();
        over.into_iter().for_each(Open::done);
        for (id, tabs) in ask {
            ask_aliases(id, tabs, cx);
        }
    }

    /// Asks request `id`'s host whether any of `tabs` is another path to one
    /// of its files.
    fn ask_aliases(id: u64, tabs: BTreeSet<PathBuf>, cx: &mut App) {
        let Some(open) = cx.global_mut::<Opens>().get(id) else {
            return;
        };
        let (connection, asked) = (open.connection.clone(), tabs.clone());
        let asking = cx.spawn(async move |cx| {
            let there = identities(&connection, asked).await;
            cx.update(|cx| {
                let Some(open) = cx.global_mut::<Opens>().get(id) else {
                    return;
                };
                let files = open.identities.iter().flatten();
                let any = files.into_iter().any(|file| there.contains(file));
                if let Some(aliases) = &mut open.aliases {
                    aliases.any = Some(any);
                }
                look_soon(cx);
            });
        });
        if let Some(open) = cx.global_mut::<Opens>().get(id) {
            // In place of any asked of other tabs, which is dropped.
            open.aliases = Some(Aliases {
                tabs,
                any: None,
                _asking: asking,
            });
        }
    }

    /// Whether the host has said all it has been asked of which files are
    /// whose, and every look at the tabs is over.
    #[cfg(test)]
    pub(super) fn told(cx: &App) -> bool {
        let opens = cx.global::<Opens>();
        !opens.looking
            && (opens.opens.iter()).all(|open| {
                open.identities.is_some() && open.aliases.as_ref().is_none_or(|a| a.any.is_some())
            })
    }

    /// The file of every tab of every remote window, with its host.
    fn open_tabs(cx: &App) -> Vec<(HostId, PathBuf)> {
        (cx.windows().into_iter())
            .filter_map(|window| window.downcast::<Workbench>())
            .filter_map(|window| window.read(cx).ok())
            .filter_map(|workbench| match workbench.location()? {
                ProjectLocation::Remote { host, .. } => Some((host, workbench)),
                ProjectLocation::Local(_) => None,
            })
            .flat_map(|(host, workbench)| {
                let panes = workbench.pane_group(cx).panes();
                (panes.into_iter())
                    .flat_map(|pane| pane.read(cx).tabs())
                    .filter_map(|tab| Some((host.clone(), tab.path.clone()?)))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// A remote window's hosts before and after its first connect: a call
/// waits for the connect, then goes to the [`RemoteHost`], or fails if it
/// failed.
#[cfg(unix)]
mod pending {
    use std::{
        collections::HashMap,
        ffi::{OsStr, OsString},
        io,
        path::{Path, PathBuf},
        sync::{Arc, Condvar, Mutex, MutexGuard},
    };

    use fe_host::{
        Created, DirEntry, DiskStamp, FilesStream, FsChange, FsHost, HostSet, ListReply,
        ListRequest, Placed, ProcSpec, ProcessHost, ProcessIo, PtyHost, PtyIo, PtySize,
        SearchFailed, SearchFilter, SearchHost, SearchOptions, SearchQuery, SearchStream, Stat,
        Stream, Subscription, TrashRecord, WatchHost, WriteError, WriteExpect,
    };
    use fe_remote_client::{LinkError, RemoteHost};
    use fe_remote_proto::WINDOW_ENV;

    #[derive(Default)]
    enum Slot {
        /// The first connect hasn't ended.
        #[default]
        Waiting,
        Ready(RemoteHost),
        /// It failed, or was cancelled, before the first connection.
        Failed,
    }

    /// Where a link's host is.
    #[derive(Default)]
    pub(super) struct Pending {
        slot: Mutex<Slot>,
        changed: Condvar,
    }

    impl Pending {
        fn lock(&self) -> MutexGuard<'_, Slot> {
            self.slot.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// A connect is starting: calls wait for it, unless there's a host
        /// already, whose connection it replaces.
        pub(super) fn wait(&self) {
            let mut slot = self.lock();
            if matches!(*slot, Slot::Failed) {
                *slot = Slot::Waiting;
            }
        }

        pub(super) fn ready(&self, host: RemoteHost) {
            *self.lock() = Slot::Ready(host);
            self.changed.notify_all();
        }

        /// The connect failed: the calls waiting fail, as do those after,
        /// unless there's a host, whose connection says so itself.
        pub(super) fn failed(&self) {
            let mut slot = self.lock();
            if matches!(*slot, Slot::Waiting) {
                *slot = Slot::Failed;
            }
            self.changed.notify_all();
        }

        pub(super) fn ready_host(&self) -> Option<RemoteHost> {
            match &*self.lock() {
                Slot::Ready(host) => Some(host.clone()),
                _ => None,
            }
        }

        /// The host, waiting for the connect if it hasn't ended.
        fn host(&self) -> io::Result<RemoteHost> {
            let mut slot = self.lock();
            loop {
                match &*slot {
                    Slot::Ready(host) => return Ok(host.clone()),
                    Slot::Failed => return Err(LinkError::Disconnected.into()),
                    Slot::Waiting => {
                        slot = (self.changed.wait(slot)).unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
        }

        /// The host if connected; never waits, for calls that may come from
        /// the UI thread.
        fn now(&self) -> io::Result<RemoteHost> {
            self.ready_host()
                .ok_or_else(|| LinkError::Disconnected.into())
        }
    }

    /// The hosts that call through `host`.
    pub(super) fn host_set(host: Arc<PendingHost>) -> HostSet {
        HostSet {
            fs: host.clone(),
            watch: host.clone(),
            search: host.clone(),
            process: host.clone(),
            pty: host,
        }
    }

    /// One window's way to its link's host.
    pub(super) struct PendingHost {
        pending: Arc<Pending>,
        /// What the window's terminals name it by.
        window: u64,
    }

    impl PendingHost {
        pub(super) fn new(pending: Arc<Pending>, window: u64) -> Self {
            Self { pending, window }
        }
    }

    impl FsHost for PendingHost {
        fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
            self.pending.host()?.read(path)
        }

        fn write_atomic(
            &self,
            path: &Path,
            bytes: &[u8],
            expect: WriteExpect,
        ) -> Result<DiskStamp, WriteError> {
            (self.pending.host())
                .map_err(WriteError::Io)?
                .write_atomic(path, bytes, expect)
        }

        fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
            self.pending.host()?.stat(path)
        }

        fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
            self.pending.host()?.list_dir(path)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.pending.host()?.canonicalize(path)
        }

        fn list_tree(&self, request: &ListRequest) -> ListReply {
            match self.pending.host() {
                Ok(host) => host.list_tree(request),
                Err(error) => ListReply {
                    result: Err(error),
                    id: None,
                    lost: None,
                },
            }
        }

        fn create_recorded(
            &self,
            root: &Path,
            dir: &Path,
            name: &str,
            contents: &[u8],
            folder: bool,
        ) -> io::Result<Created> {
            (self.pending.host()?).create_recorded(root, dir, name, contents, folder)
        }

        fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
            self.pending.host()?.rename(root, from, new_name)
        }

        fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
            self.pending.host()?.duplicate_recorded(root, path)
        }

        fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
            self.pending.host()?.copy_into_recorded(root, path, dir)
        }

        fn paste_name(
            &self,
            root: &Path,
            path: &Path,
            dir: &Path,
            planned: &[OsString],
        ) -> io::Result<OsString> {
            self.pending.host()?.paste_name(root, path, dir, planned)
        }

        fn move_into(
            &self,
            root: &Path,
            from: &Path,
            dir: &Path,
            name: &OsStr,
        ) -> io::Result<PathBuf> {
            self.pending.host()?.move_into(root, from, dir, name)
        }

        fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
            self.pending.host()?.trash_recorded(root, paths)
        }

        fn restores_from_trash(&self) -> bool {
            self.pending
                .now()
                .is_ok_and(|host| host.restores_from_trash())
        }

        fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
            self.pending.host()?.restore(root, trashed)
        }

        fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
            self.pending.host()?.in_trash(trashed)
        }

        fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
            self.pending.host()?.exists(root, path)
        }

        fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
            self.pending.host()?.truncate(root, path)
        }
    }

    impl WatchHost for PendingHost {
        fn watch(&self, root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
            self.pending.host()?.watch(root)
        }
    }

    impl SearchHost for PendingHost {
        fn search(
            &self,
            root: &Path,
            query: &SearchQuery,
            options: &SearchOptions,
            filter: &SearchFilter,
        ) -> SearchStream {
            match self.pending.host() {
                Ok(host) => host.search(root, query, options, filter),
                Err(error) => Stream::ended_with(Err(SearchFailed::Io(error))),
            }
        }

        fn files(&self, root: &Path, filter: &SearchFilter) -> FilesStream {
            match self.pending.host() {
                Ok(host) => host.files(root, filter),
                Err(error) => Stream::ended_with(Err(SearchFailed::Io(error))),
            }
        }
    }

    /// Never waits: a terminal opens its pty on the UI thread.
    impl PtyHost for PendingHost {
        fn open(
            &self,
            shell: Option<(String, Vec<String>)>,
            cwd: &Path,
            mut env: HashMap<String, String>,
            size: PtySize,
        ) -> io::Result<PtyIo> {
            env.insert(WINDOW_ENV.to_owned(), self.window.to_string());
            self.pending.now()?.open(shell, cwd, env, size)
        }
    }

    /// Never waits, as a pty's open doesn't.
    impl ProcessHost for PendingHost {
        fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
            self.pending.now()?.spawn(spec)
        }

        fn which(&self, program: &OsStr) -> Option<PathBuf> {
            self.pending.now().ok()?.which(program)
        }

        fn login_path(&self) -> Option<OsString> {
            self.pending.now().ok()?.login_path()
        }
    }
}

#[cfg(test)]
mod reconnect_grace_tests {
    use super::connect_config;

    #[test]
    fn the_connect_config_carries_the_setting() {
        for minutes in [1, 10, 60] {
            let config = connect_config(minutes);
            assert_eq!(config.reconnect_grace, Some(minutes));
            let default = fe_remote_proto::Config::default();
            assert_eq!(
                (config.protocol, config.build, config.window),
                (default.protocol, default.build, default.window)
            );
        }
    }
}

/// The redial's `Hello.resume`, from the link's own lost-and-backoff path,
/// with no window.
#[cfg(all(test, unix))]
mod pty_resume_tests {
    use super::*;
    use fe_host::{LinkNotice, PtyEnds, PtyHost as _, PtySize, PtyStream};
    use fe_remote_proto::{BUILD, Config, Location, Mux, PathBytes};
    use gpui::TestAppContext;
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc;
    use std::time::Instant;

    const WAIT: Duration = Duration::from_secs(30);

    fn read_until(io: &mut UnixStream, text: &str) {
        let mut output = Vec::new();
        let mut buf = [0; 4096];
        while !String::from_utf8_lossy(&output).contains(text) {
            let n = io.read(&mut buf).expect("output within the limit");
            assert!(n > 0, "closed: {:?}", String::from_utf8_lossy(&output));
            output.extend_from_slice(&buf[..n]);
        }
    }

    #[gpui::test]
    fn a_reconnect_lists_the_ptys_so_they_resume(cx: &mut TestAppContext) {
        // The link's end is heard from the mux's thread.
        cx.executor().allow_parking();
        // Short, for the socket's path.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let paths = tenmoku_server::Paths::new(BUILD, Some(dir.path()), Some(dir.path())).unwrap();
        let daemon = tenmoku_server::Daemon::claim(paths, Default::default())
            .unwrap()
            .expect("no other daemon in the test's folder");
        let links = Arc::new(Mutex::new(Vec::new()));
        let dialed = links.clone();
        cx.update(|cx| {
            set_dialer(
                cx,
                Arc::new(move |dial: Dial| {
                    let (client, server) = UnixStream::pair().unwrap();
                    dialed.lock().unwrap().push(client.try_clone().unwrap());
                    let daemon = daemon.clone();
                    std::thread::spawn(move || {
                        let _ = daemon.serve(tenmoku_server::socket_link(server).unwrap());
                    });
                    let config = Config {
                        heartbeat: None,
                        ..Config::default()
                    };
                    let location = Location {
                        destination: dial.host.destination(),
                        path: PathBytes(dial.path.as_bytes().to_vec()),
                    };
                    let link = tenmoku_server::socket_link(client).unwrap();
                    let (mux, welcome) = Mux::client(link, config, location, dial.resume).unwrap();
                    Ok(Connection::over(mux, welcome))
                }),
            );
        });
        let location = ProjectLocation::parse("ssh://neon/tenmoku-remote-test/app").unwrap();
        let link = cx.update(|cx| connect_remote(&location, cx));
        cx.run_until_parked();

        let host = link
            .read_with(cx, |link, _| link.pending.ready_host())
            .expect("connected");
        let script = "stty -echo -onlcr; echo up; read x; echo again $x; read x";
        let size = PtySize {
            rows: 24,
            cols: 80,
            cell_width: 8,
            cell_height: 16,
        };
        let shell = (
            "/bin/sh".to_owned(),
            vec!["-c".to_owned(), script.to_owned()],
        );
        let opened = host
            .open(Some(shell), Path::new("/"), HashMap::new(), size)
            .unwrap();
        let PtyEnds::Stream(PtyStream {
            mut io,
            mut control,
            ..
        }) = opened.ends
        else {
            panic!("a remote pty that isn't a stream");
        };
        io.set_read_timeout(Some(WAIT)).unwrap();
        let (told, notices) = mpsc::channel();
        control.watch_link(Box::new(move |notice| {
            let _ = told.send(notice);
        }));
        read_until(&mut io, "up");

        let connection = link
            .read_with(cx, |link, _| link.conn())
            .and_then(|conn| conn.current())
            .expect("connected");
        let cut = links.lock().unwrap().pop().expect("a link");
        cut.shutdown(std::net::Shutdown::Both).unwrap();
        let until = Instant::now() + WAIT;
        while connection.mux().lost().is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(notices.recv_timeout(WAIT), Ok(LinkNotice::Reconnecting));
        io.write_all(b"two\n").unwrap();
        cx.run_until_parked();
        // The backoff's first wait.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        assert_eq!(notices.recv_timeout(WAIT), Ok(LinkNotice::Resumed));
        read_until(&mut io, "again two");
        control.kill();
        link.update(cx, |link, cx| link.disconnect(cx));
    }
}
