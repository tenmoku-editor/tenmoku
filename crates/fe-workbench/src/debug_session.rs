//! Debug sessions in the workbench (docs/decisions/r1b9dw3g0g-debugger.md
//! §§5, 7, 8 and 10; card D7): starting a launch configuration, its
//! pre-launch build, the program's own terminal tab, breakpoints sent as
//! they change, stops opened at their row, and the commands.
//!
//! - **One [`Debugger`] per window**, made with its workbench ([`init`]) and
//!   found through [`Workbench::debugger`] or [`debugger_of`]. It holds the
//!   window's start's session, one at a time (starting another stops it),
//!   and the child sessions its adapter asks for (`startDebugging`, D23),
//!   started beside it on the same host, theirs too.
//! - **The UI follows one session** ([`Debugger::focus_session`]): every
//!   accessor that says "the session", and every [`DebuggerEvent`], is of
//!   that one; a switch tells its state, stop and breakpoints afresh, and
//!   [`SessionsEvent`] tells the switch and the others' output. It moves
//!   on `debug.show_session`'s pick, when a session stops while the one
//!   followed isn't stopped, and to a child's parent when the child ends.
//!   Stopping a session stops its children; a session's end does too, and
//!   a child that ended goes. See `docs/decisions/5tg8kxgysv-multiple-debug-sessions.md`.
//! - **Commands** (`workbench_commands.rs`): `debug.start` shows the
//!   configuration picker ([`picker`]), or continues a stopped session;
//!   `debug.stop` ends the session (or a start under way); `debug.rerun_last`
//!   resolves the last configuration again and starts it afresh;
//!   `debug.show_log` opens the adapter protocol log in a read-only tab.
//! - **Starts** are numbered: each one, from reading the configurations to
//!   the session's launch, is the debugger's start under way until it
//!   launches or is given up, and any step that finds a newer start, or
//!   none, does nothing. `debug.stop`, untrusting the folder and a new root
//!   give it up.
//! - **Trust** (§8). A configuration comes from the project, so starting
//!   one needs the folder's live trust, checked on every path just before
//!   the launch (after a pre-launch build too). An untrusted folder's
//!   configurations are listed but never started: the toast reads "Trust
//!   this folder to debug its programs", with Trust Folder.
//!   Untrusting the folder, or changing the root, stops the session.
//! - **Attach** (D20). An attach configuration attaches to its `pid`; one
//!   whose pid is `"pick"` shows the process picker
//!   ([`crate::process_picker`]) first, as the start's first step: picking
//!   a process carries the start on with its id, and dismissing the picker
//!   gives the start up. Each start picks afresh, reruns too.
//! - **Pre-launch** (§7). A `pre_launch_task` runs through
//!   [`Workbench::run_task_reading`] (its tab, its matcher into Problems),
//!   and the session starts only if it exits 0; a detected Cargo
//!   configuration's build runs the same way, and its program is the
//!   executable cargo's `compiler-artifact` message names
//!   ([`launch::cargo_artifact`]). A task whose tab closes first gives the
//!   start up.
//! - **Java** (D21b, [`crate::debug_java`]): a configuration of the `java`
//!   adapter asks the root's jdtls for its main class and classpath, if it
//!   doesn't give them, and for java-debug's port, which its session
//!   connects to; the debugger finds java-debug's jar for jdtls.
//! - **The program's terminal** (§5). An adapter's `runInTerminal` runs its
//!   argv directly in the configuration's tab,
//!   [`TerminalPanel::add_debuggee`](crate::TerminalPanel): a task tab's
//!   look with no task bookkeeping. Only the session's own request, while it
//!   isn't stopping, in its root, trusted, is run; a tab whose program
//!   hasn't started when its session stops, or within
//!   [`TERMINAL_START`], is closed. Its rerun asks for a fresh session of
//!   the configuration, and so a fresh `runInTerminal`.
//! - **Breakpoints** (§5 "Sending"). The session starts with each file's
//!   enabled breakpoints by line on disk, as the store has them just before
//!   it launches; after that a file's set is sent again when the store says
//!   it changed or a save moved it ([`BreakpointEvent`]), never per
//!   keystroke. Each send is numbered per file, and only the last one's
//!   reply counts. What the adapter says of each breakpoint, verified,
//!   message and line, is kept for the session's life ([`Verification`]).
//! - **Stops** open the top frame's file with the caret on its row, and say
//!   "Stopped at line N"; "Running" and "Session ended" are said too.
//! - **Failures** a launch's adapter reports in its own terse words get
//!   Tenmoku's: a ptrace refusal on Linux names `kernel.yama.ptrace_scope`
//!   and its value, read through [`DebugHost::ptrace_scope`], and for an
//!   attach the process and what a scope of 1 forbids; a signing
//!   refusal on macOS says what the program needs (§10). A request that
//!   fails while the session carries on (a Continue, a breakpoint update) is
//!   said in a toast too.
//! - **Settings**: `[debug]` (`DebugSettings`), the app's as the window
//!   opens and then from `reload_settings`, applies to the sessions started
//!   after it changes: the user's adapters, `debug.log_payloads` and
//!   `debug.timeouts`.
//!
//! **For the cards after this one** (D6's gutter and band, D7b's Runs, D9's
//! panels): a [`Debugger`] emits [`DebuggerEvent`]s, a start under way and
//! given up, the session's state, each stop with its file, row and frame,
//! output and breakpoint verification, and answers [`Debugger::controls`]
//! for the toolbar.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fe_buffer::Buffer;
use fe_config::debug_settings::DebugSettings;
use fe_dap::{
    AdapterLauncher, AdapterSpec, ChildReply, Clock, Control, Controls, DapEvent, Disabled,
    EndReason, Epoch, HostOs, LocalLauncher, LogEntry, RequestError, Resume, Session, SessionError,
    SessionOptions, SessionState, SystemClock, TerminalReply, TerminalStarted, Timeouts,
    protocol::{
        Breakpoint as AdapterBreakpoint, BreakpointBody, BreakpointsBody,
        ExceptionBreakpointsFilter, OutputBody, SetBreakpointsArguments,
        SetExceptionBreakpointsArguments, Source, SourceBreakpoint, StackFrame, request,
    },
};
use fe_editor::EditorModel;
use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle,
    Focusable as _, Global, Subscription, Task, WeakEntity, Window,
};
use kiln_l10n::tr;

use crate::{
    RootChanged, TerminalPanel, TrustChanged, Workbench,
    debug_breakpoints::{BreakpointEvent, BreakpointStore},
    launch_defs::{
        self, LaunchConfig, Pid, PreLaunch, Program, Request,
        variables::{ActiveFile, Values},
    },
    run_consent::{self, Gate},
    task_commands::project_files,
    task_defs::{self, Group, Task as ProjectTask, TaskCommand},
    task_run::TaskExit,
    terminal_panel::{Debuggee, DebuggeeRerun},
    workbench::toast::{self, Toast},
};

pub(crate) mod commands;
pub(crate) mod launch;
pub(crate) mod picker;

/// The workbench root's key context flag while a session is starting or
/// hasn't ended.
pub const DEBUG_SESSION: &str = "debug_session";
/// … while it's paused for the stepping keys ([`Debugger::is_paused`]).
pub const DEBUG_STOPPED: &str = "debug_stopped";
/// … while it's starting, running, restarting or ending.
pub const DEBUG_RUNNING: &str = "debug_running";

/// How long a debuggee's tab may take to start its program before the
/// adapter is told it couldn't, and the tab closes.
pub const TERMINAL_START: Duration = Duration::from_secs(10);

/// What sessions start on: the launcher (by default fe-dap's
/// [`LocalLauncher`], given `debug.timeouts.connect`), its clock, the
/// host's own adapter specs (which win over every other of their name), and
/// where the ptrace scope is read. Tests set a fake ([`set_debug_host`]).
#[derive(Clone)]
pub struct DebugHost {
    /// `None` for a [`LocalLauncher`] per session.
    pub launcher: Option<Arc<dyn AdapterLauncher>>,
    pub clock: Arc<dyn Clock>,
    pub specs: Vec<AdapterSpec>,
    /// Where bare adapter commands are looked up: `None` for the login
    /// shell's `PATH`, as language servers'.
    pub login: Option<Arc<fe_lsp::LoginPath>>,
    /// Yama's `kernel.yama.ptrace_scope`, as its file holds it, if it can be
    /// read.
    pub ptrace_scope: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    /// Whose refusals are explained.
    pub os: HostOs,
}

impl Default for DebugHost {
    fn default() -> Self {
        Self {
            launcher: None,
            clock: Arc::new(SystemClock),
            specs: Vec::new(),
            login: None,
            ptrace_scope: Arc::new(launch::read_ptrace_scope),
            os: HostOs::current(),
        }
    }
}

impl DebugHost {
    /// The launcher a session starts on, with `settings`' connect timeout.
    fn launcher(&self, settings: &DebugSettings) -> Arc<dyn AdapterLauncher> {
        self.launcher.clone().unwrap_or_else(|| {
            let connect = Duration::from_millis(settings.timeouts.connect.max(1));
            Arc::new(
                LocalLauncher::new()
                    .with_clock(self.clock.clone())
                    .with_connect_timeout(connect),
            )
        })
    }
}

impl Global for DebugHost {}

/// Starts sessions on `host` from now on.
pub fn set_debug_host(cx: &mut App, host: DebugHost) {
    cx.set_global(host);
}

fn debug_host(cx: &App) -> DebugHost {
    cx.try_global::<DebugHost>().cloned().unwrap_or_default()
}

/// Where the host's bare adapter commands are looked up: the login shell's
/// `PATH` unless the host says otherwise.
pub(crate) fn adapter_login(cx: &App) -> Arc<fe_lsp::LoginPath> {
    (cx.try_global::<DebugHost>()
        .and_then(|host| host.login.clone()))
    .unwrap_or_else(launch::login_path)
}

/// A session's timeouts, from `settings`.
fn timeouts(settings: &DebugSettings) -> Timeouts {
    Timeouts {
        request: Duration::from_millis(settings.timeouts.request.max(1)),
        launch: Duration::from_millis(settings.timeouts.launch.max(1)),
    }
}

/// Each window's debugger, by its workbench.
#[derive(Default)]
struct Debuggers(HashMap<EntityId, Entity<Debugger>>);

impl Global for Debuggers {}

/// The holds the next starts' adapter resolutions wait on before their
/// session starts, one each, in turn: for tests of a start that's pending.
/// Each is sent on once its start has reached it.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct AdapterHolds(
    pub(crate) std::collections::VecDeque<(async_channel::Receiver<()>, async_channel::Sender<()>)>,
);

#[cfg(test)]
impl gpui::Global for AdapterHolds {}

/// The debugger of `workbench`'s window.
pub fn debugger_of(workbench: &Entity<Workbench>, cx: &App) -> Option<Entity<Debugger>> {
    let debuggers = cx.try_global::<Debuggers>()?;
    debuggers.0.get(&workbench.entity_id()).cloned()
}

/// A root's launch configurations, what was wrong with its launch files,
/// and its tasks, which a pre-launch task names.
#[derive(Default)]
pub(crate) struct Listing {
    pub configs: Vec<LaunchConfig>,
    pub diagnostics: Vec<launch_defs::LaunchDiagnostic>,
    pub tasks: Vec<ProjectTask>,
}

/// What the adapter says of one breakpoint, kept for the session's life:
/// a later `setBreakpoints` reply for its file, or a `breakpoint` event
/// naming its id, replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
    /// The line it was sent on, from 1: its line on disk.
    pub line: u32,
    pub verified: bool,
    /// Why it isn't verified, or the adapter's remark.
    pub message: Option<String>,
    /// Where the adapter put it, from 1, if it said: drawn there for the
    /// session's life, never persisted.
    pub adapter_line: Option<u32>,
    /// The adapter's id for it, which its `breakpoint` events name.
    pub id: Option<i64>,
}

/// Where the program stopped: the top frame of the stopped thread.
#[derive(Clone, Debug, PartialEq)]
pub struct StopLocation {
    pub epoch: Epoch,
    pub thread_id: i64,
    pub frame: StackFrame,
    /// The frame's file, if it has one.
    pub path: Option<PathBuf>,
    /// The frame's row, from 0.
    pub row: u32,
}

/// What a [`Debugger`] tells as its session goes.
#[derive(Clone, Debug, PartialEq)]
pub enum DebuggerEvent {
    /// A start is under way: its configuration is read, built or resolved.
    /// Its session's [`State`](Self::State) follows, or
    /// [`StartGivenUp`](Self::StartGivenUp).
    Starting(String),
    /// The start under way was stopped, failed or was replaced, before its
    /// session launched.
    StartGivenUp,
    /// The session's state changed: it started, ran, stopped, ended; or it
    /// stopped again, at a new epoch, while stopped: the last stop's
    /// [`Debugger::stop_location`] is over, and [`Stopped`](Self::Stopped)
    /// follows once the new one's frames come.
    State(SessionState),
    /// The session's configuration is complete ([`DapEvent::Configured`]),
    /// whatever its state: the program may have stopped before.
    Configured,
    /// The program stopped there, and the file opened at its row.
    Stopped(StopLocation),
    /// Program output.
    Output(OutputBody),
    /// What the adapter says of a file's breakpoints changed
    /// ([`Debugger::verification`]).
    Breakpoints(PathBuf),
}

/// What a [`Debugger`] tells of its several sessions (D23), beside the
/// [`DebuggerEvent`]s, which are all of the session the UI follows.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionsEvent {
    /// The UI follows session `to` now, instead of `from`. The
    /// [`DebuggerEvent`]s that follow tell where `to` is: its state, its
    /// stop if it's stopped, and its files' breakpoints.
    Focused { from: Option<u64>, to: u64 },
    /// Output of session `id`, which the UI doesn't follow.
    Output { id: u64, body: Box<OutputBody> },
    /// Session `id`, a child that ended, is gone: nothing more comes of it.
    Retired(u64),
}

/// One of the window's sessions, as the session picker lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: u64,
    pub parent: Option<u64>,
    /// How many parents it has: 0 for the start's.
    pub depth: usize,
    pub name: String,
    pub state: SessionState,
    /// Whether the UI follows it.
    pub focused: bool,
}

/// A start under way: its configuration read, its pre-launch build, or its
/// configuration resolved.
struct Starting {
    id: u64,
    name: String,
    _work: Option<Task<()>>,
}

/// One file's last `setBreakpoints`.
struct FileSend {
    /// Which send it is: 0 for the session's own, as it configured.
    generation: u64,
    lines: Vec<u32>,
    /// The store's change of the file it carries ([`Running::changes`]).
    change: u64,
}

/// Run to cursor's hidden breakpoint (§5): sent with its file's set until
/// the first stop after the one it was asked in, whatever that stop's
/// reason, then taken out.
pub(crate) struct OneShot {
    /// The file's canonical path.
    pub(crate) path: PathBuf,
    /// Its line on disk, from 1.
    pub(crate) line: u32,
    /// The stop it was asked in.
    pub(crate) epoch: Epoch,
    /// Which run to cursor set it, so a reply to an earlier one's send
    /// continues nothing.
    pub(crate) token: u64,
    /// Its run's sends not yet answered: its own file's, and those taking
    /// earlier hidden breakpoints out ([`Running::unconfirmed`]). It
    /// continues once all are answered.
    pub(crate) pending: usize,
    /// Whether one of them failed: then it doesn't continue.
    pub(crate) failed: bool,
}

/// One of the window's sessions.
struct Running {
    id: u64,
    /// The session whose adapter asked for it (`startDebugging`, D23), if
    /// it's a child.
    parent: Option<u64>,
    /// Its configuration's name: a child's own `name`, if it gives one.
    name: String,
    /// The process it attached to, if it's an attach.
    attach: Option<u32>,
    /// Its adapter's name, which the exception filters chosen are kept by.
    adapter: String,
    /// The extension's spec its adapter is held to, if it's an extension's:
    /// a child is held to its parent's.
    consented: Option<AdapterSpec>,
    /// The canonical root it debugs.
    root: PathBuf,
    session: Session,
    state: SessionState,
    /// Stopped by the user, the folder's trust or the root: nothing it asks
    /// for runs any more.
    stopping: bool,
    stop: Option<StopLocation>,
    /// By canonical path.
    verification: BTreeMap<PathBuf, Vec<Verification>>,
    /// Each file's last send.
    sent: BTreeMap<PathBuf, FileSend>,
    /// Run to cursor's hidden breakpoint, while it's set.
    one_shot: Option<OneShot>,
    /// Files whose set the adapter may still hold an earlier hidden
    /// breakpoint in: one taken out, until a send of the file without it
    /// is answered. Run to cursor sends them again, and continues only
    /// once they're answered.
    unconfirmed: BTreeSet<PathBuf>,
    /// The number the next send gets.
    next_send: u64,
    /// By canonical path: the store's change of the file that the send
    /// whose reply last set its verification carried. A `breakpoint` event
    /// answers no send.
    answered: BTreeMap<PathBuf, u64>,
    /// By canonical path: how many times the store has said the file
    /// changed since the start's session began; a child counts on from its
    /// parent's count. One change is the same number in every session, so
    /// the gutter's wait for one is answered by whichever session the UI
    /// follows (D23).
    changes: BTreeMap<PathBuf, u64>,
    /// Files whose breakpoints changed before the session was configured:
    /// sent once it is.
    pending: BTreeSet<PathBuf>,
    /// The debuggee tabs whose program hasn't started.
    unstarted: Vec<EntityId>,
    /// The stop epoch last seen: one that moves on retires the stop's place.
    seen_epoch: Epoch,
    /// Opening the stopped file, while it's read: dropped with its stop.
    navigation: Option<Task<()>>,
    /// Hands the session's events to the workbench.
    _pump: Task<()>,
    /// To the root's breakpoint store.
    _store: Option<Subscription>,
    store: Option<Entity<BreakpointStore>>,
}

/// A window's debugger: see the [module](self).
pub struct Debugger {
    window: AnyWindowHandle,
    terminal: WeakEntity<TerminalPanel>,
    settings: DebugSettings,
    next_id: u64,
    starting: Option<Starting>,
    /// The declared ports of the configuration starting or running
    /// ([`Workbench::declare_ports`]).
    ports: Option<Subscription>,
    /// The window's sessions (D23): a start's, then the children its
    /// adapter asks for, each after its parent. A start replaces them all,
    /// and a child goes once it has ended.
    sessions: Vec<Running>,
    /// The session the UI follows: the start's, until another is picked
    /// (`debug.show_session`), or stops while it doesn't.
    focused: Option<u64>,
    /// The configuration last started, by name, for `debug.rerun_last`.
    last: Option<String>,
    /// java-debug's jar, for jdtls (D21b).
    pub(crate) java: crate::debug_java::JavaJar,
    /// The extra arguments `debug.start_with_args` gave each configuration
    /// at its last fresh start, by name, which its reruns
    /// (`debug.rerun_last`, its debuggee tab's) add again.
    extra_args: HashMap<String, Vec<String>>,
    /// The arguments `debug.start_with_args` asked for, which the next
    /// configuration picked from the picker starts with.
    pending_args: Option<Vec<String>>,
    /// The exception filters turned on in the Debug tool window (D9), by
    /// adapter: each of its sessions starts with them, rather than the
    /// adapter's defaults, for the window's life.
    chosen_filters: HashMap<String, Vec<String>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DebuggerEvent> for Debugger {}
impl EventEmitter<SessionsEvent> for Debugger {}

impl Debugger {
    /// The session the UI follows ([`Debugger::focus_session`]): the
    /// session of the accessors below, which say "the session".
    fn focused(&self) -> Option<&Running> {
        let id = self.focused?;
        self.sessions.iter().find(|running| running.id == id)
    }

    fn focused_mut(&mut self) -> Option<&mut Running> {
        let id = self.focused?;
        self.current(id)
    }

    /// Session `id`, if it's one of the window's.
    fn running(&self, id: u64) -> Option<&Running> {
        self.sessions.iter().find(|running| running.id == id)
    }

    /// The window's sessions, each after its parent, the start's first;
    /// none once a start replaces them.
    pub fn sessions(&self) -> Vec<SessionInfo> {
        let mut listed = Vec::new();
        self.list_children(None, 0, &mut listed);
        listed
    }

    fn list_children(&self, parent: Option<u64>, depth: usize, listed: &mut Vec<SessionInfo>) {
        for running in self.sessions.iter().filter(|r| r.parent == parent) {
            listed.push(SessionInfo {
                id: running.id,
                parent,
                depth,
                name: running.name.clone(),
                state: running.state.clone(),
                focused: self.focused == Some(running.id),
            });
            self.list_children(Some(running.id), depth + 1, listed);
        }
    }

    /// Session `id` and its children's, their children's and so on.
    fn tree(&self, id: u64) -> Vec<u64> {
        let mut tree = vec![id];
        let mut at = 0;
        while at < tree.len() {
            let parent = tree[at];
            let children = self.sessions.iter().filter(|r| r.parent == Some(parent));
            tree.extend(children.map(|running| running.id));
            at += 1;
        }
        tree
    }

    /// Has the UI follow session `id` (`debug.show_session`): the toolbar,
    /// the run widget, the gutter, Call Stack, Variables and the console.
    /// Whether it's one of the window's.
    pub fn focus_session(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        if self.running(id).is_none() {
            return false;
        }
        if self.focused == Some(id) {
            return true;
        }
        let from = self.focused.replace(id);
        // Every file either session has said something of is drawn again.
        let mut paths: BTreeSet<PathBuf> = BTreeSet::new();
        for running in [from, Some(id)].into_iter().flatten() {
            if let Some(running) = self.running(running) {
                paths.extend(running.verification.keys().cloned());
            }
        }
        cx.emit(SessionsEvent::Focused { from, to: id });
        if let Some(running) = self.running(id) {
            cx.emit(DebuggerEvent::State(running.state.clone()));
        }
        if let Some(stop) = self.stop_location().cloned() {
            cx.emit(DebuggerEvent::Stopped(stop));
        }
        for path in paths {
            cx.emit(DebuggerEvent::Breakpoints(path));
        }
        cx.notify();
        true
    }

    /// What the UI follows instead of a session going, from its parent
    /// `parent` up: the nearest live one, else the start's.
    fn fallback(&self, parent: u64) -> Option<u64> {
        let mut at = self.running(parent);
        while let Some(running) = at {
            if running.live() {
                return Some(running.id);
            }
            at = running.parent.and_then(|parent| self.running(parent));
        }
        self.root_session_id()
    }

    /// Drops session `id`, a child that ended (D23): its children become
    /// its parent's, the UI follows another if it followed it, and
    /// [`SessionsEvent::Retired`] says it's gone.
    fn retire(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(at) = self.sessions.iter().position(|running| running.id == id) else {
            return;
        };
        let Some(parent) = self.sessions[at].parent else {
            // The start's session stays, ended.
            return;
        };
        for running in &mut self.sessions {
            if running.parent == Some(id) {
                running.parent = Some(parent);
            }
        }
        if self.focused == Some(id)
            && let Some(to) = self.fallback(parent)
        {
            self.focus_session(to, cx);
        }
        self.sessions.remove(at);
        cx.emit(SessionsEvent::Retired(id));
        cx.notify();
    }

    /// Tells `event` of session `id`, if the UI follows it.
    fn tell(&self, id: u64, event: DebuggerEvent, cx: &mut Context<Self>) {
        if self.focused == Some(id) {
            cx.emit(event);
        }
    }

    /// The session's state: the last one's once it has ended, `None` if
    /// none has started.
    pub fn state(&self) -> Option<SessionState> {
        self.focused().map(|running| running.state.clone())
    }

    /// The configuration of the start under way, if one is.
    pub fn starting(&self) -> Option<&str> {
        self.starting.as_ref().map(|start| start.name.as_str())
    }

    /// Whether a session is starting or hasn't ended.
    pub fn is_active(&self) -> bool {
        self.starting.is_some() || self.focused().is_some_and(|running| !running.ended())
    }

    /// Which controls are enabled now and why the others aren't: from the
    /// session (§2, D2b); while a start is under way only Stop, which gives
    /// it up; all off with neither.
    pub fn controls(&self) -> Controls {
        if self.starting.is_some() {
            return Controls {
                stop: Control::Enabled,
                ..Controls::none(Disabled::Starting)
            };
        }
        match self.focused() {
            Some(running) if !running.ended() => running.session.controls(),
            _ => Controls::none(Disabled::Ended),
        }
    }

    /// Where the program is stopped, while it is.
    pub fn stop_location(&self) -> Option<&StopLocation> {
        let running = self.focused()?;
        let stop = running.stop.as_ref()?;
        let current = running.state == SessionState::Stopped && running.live();
        (current && stop.epoch == running.session.epoch()).then_some(stop)
    }

    /// What the adapter said of the breakpoints of the file at canonical
    /// `path`, by line, this session.
    pub fn verification(&self, path: &Path) -> &[Verification] {
        (self.focused())
            .and_then(|running| running.verification.get(path))
            .map_or(&[], Vec::as_slice)
    }

    /// The generation of the last `setBreakpoints` sent for the file at
    /// canonical `path` this session (0 is the session's own, as it
    /// configured).
    pub fn send_generation(&self, path: &Path) -> Option<u64> {
        (self.focused())
            .and_then(|running| running.sent.get(path))
            .map(|send| send.generation)
    }

    /// The store's change of the file that the send that will carry its
    /// latest change carries: a file whose change waits for the session to
    /// be configured gets the latest, else the last sent's. Its reply, or
    /// a later one, answers the change; an earlier send's doesn't. Changes
    /// are counted alike in every session ([`Running::changes`]), so a
    /// wait for one is answered by the session the UI follows, whichever.
    pub fn awaited_generation(&self, path: &Path) -> Option<u64> {
        let running = self.focused()?;
        if running.pending.contains(path) {
            return Some(running.changes.get(path).copied().unwrap_or(0));
        }
        running.sent.get(path).map(|send| send.change)
    }

    /// The store's change of the file that the send whose reply the file's
    /// [`verification`](Self::verification) is carried, if any: a
    /// `breakpoint` event changes the verification but answers no send.
    pub fn answered_generation(&self, path: &Path) -> Option<u64> {
        (self.focused())
            .and_then(|running| running.answered.get(path))
            .copied()
    }

    /// The session's number in the window, or the last one's: a restart
    /// keeps it.
    pub fn session_id(&self) -> Option<u64> {
        self.focused().map(|running| running.id)
    }

    /// The number of the start's session, whose children the others are,
    /// or the last one's.
    pub fn root_session_id(&self) -> Option<u64> {
        let root = self
            .sessions
            .iter()
            .find(|running| running.parent.is_none());
        root.map(|running| running.id)
    }

    /// The configuration of the session, or of the last one.
    pub fn configuration(&self) -> Option<&str> {
        self.focused().map(|running| running.name.as_str())
    }

    /// The session, or the last one, for requests of the cards after this
    /// one (D8's steps, D9's panels).
    pub fn session(&self) -> Option<&Session> {
        self.focused().map(|running| &running.session)
    }

    /// The session's protocol log, or the last one's.
    pub fn log(&self) -> Vec<LogEntry> {
        (self.focused()).map_or_else(Vec::new, |running| running.session.log())
    }

    /// The `[debug]` settings the next session starts with.
    pub fn settings(&self) -> &DebugSettings {
        &self.settings
    }

    /// Whether the session is stopped for the stepping keys: Stopped, with
    /// no resume asked for since, and not stopping, so stepping is enabled
    /// (D2b's control-state query). F10 and F11 step only then (§6, §13
    /// Q4): resuming or uncertain, Linux's menu bar and fullscreen keep
    /// them.
    pub fn is_paused(&self) -> bool {
        (self.focused()).is_some_and(|running| {
            running.live()
                && running.state == SessionState::Stopped
                && running.session.controls().step.is_enabled()
        })
    }

    /// The workbench root's key context flags for the debugger (§6):
    /// `debug_session` while a session is starting or hasn't ended, and
    /// then `debug_stopped` while it [is paused](Self::is_paused), else
    /// `debug_running`.
    pub fn key_flags(&self) -> Vec<&'static str> {
        if !self.is_active() {
            return Vec::new();
        }
        let state = match self.is_paused() {
            true => DEBUG_STOPPED,
            false => DEBUG_RUNNING,
        };
        vec![DEBUG_SESSION, state]
    }

    /// Run to cursor's hidden breakpoint, while it's set: its file and line
    /// on disk.
    pub fn run_to_cursor_target(&self) -> Option<(&Path, u32)> {
        let one_shot = self.focused()?.one_shot.as_ref()?;
        Some((one_shot.path.as_path(), one_shot.line))
    }

    /// The exception filters the session's adapter offers, or the last
    /// session's, each with whether it's on: as chosen in the Debug tool
    /// window ([`Debugger::set_exception_filter`]), else as the adapter's
    /// default has it. Empty with no session yet.
    pub fn exception_filters(&self) -> Vec<(ExceptionBreakpointsFilter, bool)> {
        let Some(running) = self.focused() else {
            return Vec::new();
        };
        let offered = (running.session.capabilities())
            .exception_breakpoint_filters
            .unwrap_or_default();
        let chosen = self.chosen_filters.get(&running.adapter);
        (offered.into_iter())
            .map(|filter| {
                let on = match chosen {
                    Some(chosen) => chosen.contains(&filter.filter),
                    None => filter.default == Some(true),
                };
                (filter, on)
            })
            .collect()
    }

    /// Turns the exception filter `filter` on or off for the session's
    /// adapter, its sessions from now on, and sends the filters on again
    /// in a `setExceptionBreakpoints` (which replaces the set) to each of
    /// the adapter's sessions that hasn't ended.
    pub fn set_exception_filter(&mut self, filter: &str, on: bool, cx: &mut Context<Self>) {
        let filters: Vec<String> = (self.exception_filters().into_iter())
            .filter(|(offered, was)| if offered.filter == filter { on } else { *was })
            .map(|(offered, _)| offered.filter)
            .collect();
        let Some(adapter) = self.focused().map(|running| running.adapter.clone()) else {
            return;
        };
        let mut sessions = Vec::new();
        for running in self.sessions.iter().filter(|r| r.adapter == adapter) {
            // Every later configuration of the session sends them too: an
            // emulated restart launches the adapter afresh.
            running.session.set_exception_filters(filters.clone());
            sessions.push(running.id);
        }
        self.chosen_filters.insert(adapter, filters);
        for id in sessions {
            self.send_exception_filters(id, cx);
        }
        cx.notify();
    }

    /// Sends the exception filters chosen for session `id`'s adapter, if
    /// any were and the session is live: after a toggle, and after a
    /// native restart (an emulated one configures with them itself).
    fn send_exception_filters(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(running) = self.running(id).filter(|running| running.live()) else {
            return;
        };
        let Some(filters) = self.chosen_filters.get(&running.adapter).cloned() else {
            return;
        };
        let arguments = SetExceptionBreakpointsArguments {
            filters,
            ..Default::default()
        };
        let reply = (running.session).request::<request::SetExceptionBreakpoints>(&arguments);
        cx.spawn(async move |_, cx| {
            if let Err(error) = reply.await
                && worth_saying(&error)
            {
                let message = tr!("workbench-debug-exception-filters-failed");
                cx.update(|cx| toast::show(cx, Toast::error(message).detail(error.to_string())));
            }
        })
        .detach();
    }

    fn current(&mut self, id: u64) -> Option<&mut Running> {
        self.sessions.iter_mut().find(|running| running.id == id)
    }

    /// Whether start `id` is the one under way.
    fn is_starting(&self, id: u64) -> bool {
        (self.starting.as_ref()).is_some_and(|start| start.id == id)
    }

    /// Begins a start of the configuration `name` with the extra
    /// arguments `args`, giving up any other and stopping the sessions:
    /// its number. They're the configuration's from now on, for its reruns.
    fn begin_start(&mut self, name: &str, args: Vec<String>, cx: &mut Context<Self>) -> u64 {
        self.give_up_start(cx);
        self.stop_all(cx);
        self.next_id += 1;
        self.last = Some(name.to_owned());
        match args.is_empty() {
            true => self.extra_args.remove(name),
            false => self.extra_args.insert(name.to_owned(), args),
        };
        self.starting = Some(Starting {
            id: self.next_id,
            name: name.to_owned(),
            _work: None,
        });
        cx.emit(DebuggerEvent::Starting(name.to_owned()));
        self.next_id
    }

    /// Keeps `work` for start `id`, if it's still the one under way:
    /// dropping it with the start cancels it.
    fn keep_work(&mut self, id: u64, work: Task<()>) {
        if let Some(start) = self.starting.as_mut().filter(|start| start.id == id) {
            start._work = Some(work);
        }
    }

    /// Gives up the start under way, if there is one.
    fn give_up_start(&mut self, cx: &mut Context<Self>) -> bool {
        let given_up = self.starting.take().is_some();
        if given_up {
            self.release_ports();
            cx.emit(DebuggerEvent::StartGivenUp);
        }
        given_up
    }

    /// Gives up the declared ports once nothing is starting or running.
    fn release_ports(&mut self) {
        if self.starting.is_none() && self.sessions.iter().all(|r| r.ended() || r.stopping) {
            self.ports = None;
        }
    }

    /// Gives up start `id`, if it's the one under way.
    fn give_up(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.is_starting(id) {
            self.give_up_start(cx);
        }
    }

    /// Stops the session the UI follows and its children (`debug.stop`).
    /// Whether one hadn't ended.
    fn stop_focused(&mut self, cx: &mut Context<Self>) -> bool {
        match self.focused {
            Some(id) => self.stop_tree(id, cx),
            None => false,
        }
    }

    /// Stops every session: a start replaces them, or the folder's trust or
    /// root went.
    fn stop_all(&mut self, cx: &mut Context<Self>) -> bool {
        let ids: Vec<u64> = self.sessions.iter().map(|running| running.id).collect();
        let mut stopped = false;
        for id in ids {
            stopped |= self.stop_one(id, cx);
        }
        stopped
    }

    /// Stops session `id` and its children, their children and so on
    /// (D23): whether one hadn't ended.
    fn stop_tree(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let mut stopped = false;
        for id in self.tree(id) {
            stopped |= self.stop_one(id, cx);
        }
        stopped
    }

    /// Stops session `id`, if it hasn't ended: from now on nothing it asks
    /// for runs, and its debuggee tabs whose process hasn't started close.
    /// Whether it hadn't.
    fn stop_one(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(running) = self.current(id).filter(|running| !running.ended()) else {
            return false;
        };
        running.stopping = true;
        running.session.stop();
        let unstarted = std::mem::take(&mut running.unstarted);
        self.release_ports();
        self.close_tabs(unstarted, cx);
        true
    }

    /// Closes the terminal tabs showing `views` whose process hasn't started
    /// by the time the window can be updated: one that has keeps its tab.
    fn close_tabs(&self, views: Vec<EntityId>, cx: &mut Context<Self>) {
        if views.is_empty() {
            return;
        }
        let (window, terminal) = (self.window, self.terminal.clone());
        cx.defer(move |cx| {
            let Some(terminal) = terminal.upgrade() else {
                return;
            };
            let closed = window.update(cx, |_, window, cx| {
                terminal.update(cx, |terminal, cx| {
                    for view in views {
                        terminal.close_unstarted(view, window, cx);
                    }
                });
            });
            closed.ok();
        });
    }
}

impl Running {
    fn ended(&self) -> bool {
        self.state.is_ended()
    }

    /// Whether the session is configured, so a file's breakpoints go now.
    fn configured(&self) -> bool {
        matches!(
            self.state,
            SessionState::Running
                | SessionState::Stopped
                | SessionState::Resuming
                | SessionState::Uncertain
        )
    }

    /// Whether what it asks for may run: not stopping or over.
    fn live(&self) -> bool {
        !self.stopping && !self.ended()
    }

    /// The verification of a `setBreakpoints` reply for `path`, sent on
    /// `lines` carrying the store's `change` of it.
    fn verify(
        &mut self,
        path: PathBuf,
        change: u64,
        lines: &[u32],
        answered: Vec<AdapterBreakpoint>,
    ) {
        self.answered.insert(path.clone(), change);
        let verification = (lines.iter().zip(answered))
            .map(|(&line, answer)| Verification {
                line,
                verified: answer.verified,
                message: answer.message,
                adapter_line: answer.line.and_then(|line| u32::try_from(line).ok()),
                id: answer.id,
            })
            .collect();
        self.verification.insert(path, verification);
    }

    /// A `breakpoint` event's change, by the id it names. The file it's
    /// in, if known.
    fn breakpoint_event(&mut self, body: BreakpointBody) -> Option<PathBuf> {
        let changed = body.breakpoint;
        let id = changed.id?;
        let (path, verification) = (self.verification.iter_mut()).find_map(|(path, all)| {
            let found = all.iter_mut().find(|entry| entry.id == Some(id))?;
            Some((path.clone(), found))
        })?;
        if body.reason == "removed" {
            let all = self.verification.get_mut(&path)?;
            all.retain(|entry| entry.id != Some(id));
            return Some(path);
        }
        verification.verified = changed.verified;
        verification.message = changed.message;
        if let Some(line) = changed.line.and_then(|line| u32::try_from(line).ok()) {
            verification.adapter_line = Some(line);
        }
        Some(path)
    }
}

/// The source path a file's breakpoints go under.
fn source_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `breakpoints` as `setBreakpoints` sends them: by line, the rest being
/// D17's.
fn source_breakpoints(breakpoints: &[fe_dap::Breakpoint]) -> Vec<SourceBreakpoint> {
    (breakpoints.iter())
        .map(|breakpoint| SourceBreakpoint {
            line: i64::from(breakpoint.line),
            ..SourceBreakpoint::default()
        })
        .collect()
}

/// Each file's enabled breakpoints in `store`, by source path.
fn store_breakpoints(store: &BreakpointStore) -> BTreeMap<String, Vec<SourceBreakpoint>> {
    (store.files().into_iter())
        .map(|path| {
            let enabled = source_breakpoints(&store.enabled(&path));
            (source_path(&path), enabled)
        })
        .filter(|(_, breakpoints)| !breakpoints.is_empty())
        .collect()
}

/// Whether a request's failure is one to tell the user of: not one the
/// session gave up itself, or one that changed nothing.
fn worth_saying(error: &RequestError) -> bool {
    match error {
        RequestError::Failed { message, .. } => {
            !matches!(message.as_deref(), Some("cancelled" | "notStopped"))
        }
        RequestError::Timeout { .. } | RequestError::BadBody { .. } => true,
        RequestError::Ended { .. }
        | RequestError::Stale { .. }
        | RequestError::NotStopped { .. }
        | RequestError::SessionOwned { .. } => false,
    }
}

/// The app's settings now, which a window's first `reload_settings` may
/// not repeat.
fn app_debug_settings(cx: &App) -> DebugSettings {
    (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
        .map(|global| global.settings().debug.clone())
        .unwrap_or_default()
}

/// Makes each window's [`Debugger`] with its workbench, following its
/// trust, its root and its debuggee tabs' reruns.
pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        let Some(window) = window else {
            return;
        };
        let trust = cx.subscribe_self(|workbench, TrustChanged(trusted), cx| {
            if !*trusted {
                workbench.end_debugging(cx);
            }
        });
        let root = cx.subscribe_self(|workbench, _: &RootChanged, cx| {
            workbench.end_debugging(cx);
            // The last configuration was the old root's.
            if let Some(debugger) = workbench.debugger(cx) {
                debugger.update(cx, |debugger, _| {
                    debugger.last = None;
                    debugger.extra_args.clear();
                    debugger.pending_args = None;
                });
            }
        });
        let terminal = workbench.terminal().clone();
        let rerun = cx.subscribe_in(
            &terminal,
            window,
            |workbench, _, rerun: &DebuggeeRerun, window, cx| {
                // The panel keeps the root as the window opened it, a
                // symlink perhaps: both resolved.
                let root = workbench.root().map(canonical);
                if root.is_some_and(|root| root == canonical(&rerun.root)) {
                    workbench.rerun_debug_named(rerun.name.clone(), window, cx);
                }
            },
        );
        let settings = app_debug_settings(cx);
        let debugger = cx.new(|_| Debugger {
            window: window.window_handle(),
            terminal: terminal.downgrade(),
            settings,
            next_id: 0,
            starting: None,
            ports: None,
            sessions: Vec::new(),
            focused: None,
            last: None,
            java: crate::debug_java::JavaJar::default(),
            extra_args: HashMap::new(),
            pending_args: None,
            chosen_filters: HashMap::new(),
            _subscriptions: vec![trust, root, rerun],
        });
        // The toolbar gives way to modals (`debug_toolbar`).
        let modals = workbench.shell().read(cx).modals().clone();
        cx.observe(&modals, |_, _, cx| cx.notify()).detach();
        // The toolbar and the root's key context follow the session: its
        // start, state and stops, not its output.
        cx.subscribe(&debugger, |_, _, event: &DebuggerEvent, cx| {
            if !matches!(event, DebuggerEvent::Output(_)) {
                cx.notify();
            }
        })
        .detach();
        let id = cx.entity_id();
        cx.default_global::<Debuggers>().0.insert(id, debugger);
        workbench.find_java_jar(cx);
        cx.on_release(move |_, cx| {
            if cx.has_global::<Debuggers>() {
                cx.global_mut::<Debuggers>().0.remove(&id);
            }
        })
        .detach();
    })
    .detach();
}

/// `path` with its symlinks resolved, or as it is if that fails.
fn canonical(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// The toast an untrusted folder's start gets.
fn untrusted_toast() -> Toast {
    let trust =
        fe_command::CommandId::parse("workbench.trust_folder").expect("the command's id is valid");
    Toast::warning(tr!("workbench-debug-untrusted"))
        .action(tr!("workbench-debug-trust-folder"), trust)
}

/// Says `text` to a screen reader.
fn announce(cx: &mut App, text: impl Into<gpui::SharedString>) {
    fe_ui::announce(cx, text, fe_ui::Politeness::Polite);
}

/// The adapters a configuration may name, with no user settings: what the
/// consent to a folder's launch files reads them with
/// ([`crate::run_consent`]).
pub(crate) fn launch_registry(cx: &App) -> fe_dap::Registry {
    let DebugHost { specs, login, .. } = debug_host(cx);
    launch::registry(&specs, &DebugSettings::default(), login)
}

/// The task a detected Cargo configuration's build runs as: `argv` in the
/// root, a build, its rendered diagnostics matched as cargo's are.
fn cargo_build_task(argv: &[String], root: &Path) -> ProjectTask {
    ProjectTask {
        label: argv.join(" "),
        command: TaskCommand::Argv(argv.to_vec()),
        cwd: root.to_owned(),
        env: BTreeMap::new(),
        group: Some(Group::Build),
        default: false,
        source: task_defs::Source::Cargo,
        problem_matcher: None,
        ports: Vec::new(),
    }
}

impl Workbench {
    /// This window's debugger.
    pub fn debugger(&self, cx: &Context<Self>) -> Option<Entity<Debugger>> {
        let debuggers = cx.try_global::<Debuggers>()?;
        debuggers.0.get(&cx.entity_id()).cloned()
    }

    /// Applies the `[debug]` settings to the sessions started from now on.
    pub(crate) fn reload_debug_settings(
        &mut self,
        settings: &DebugSettings,
        cx: &mut Context<Self>,
    ) {
        if let Some(debugger) = self.debugger(cx) {
            debugger.update(cx, |debugger, cx| {
                debugger.settings = settings.clone();
                // What the run widget lists can start depends on them.
                cx.notify();
            });
            // `[debug.adapters.java] path` may name another jar.
            self.find_java_jar(cx);
        }
    }

    /// Reads the root's launch configurations and tasks, off the main
    /// thread: none with no root.
    pub(crate) fn read_launch_configs(&self, cx: &Context<Self>) -> Task<Listing> {
        let Some(root) = self.root().map(canonical) else {
            return Task::ready(Listing::default());
        };
        let files = project_files(cx);
        let DebugHost { specs, login, .. } = debug_host(cx);
        let extension = crate::debug_consent::handed_adapters(cx);
        let settings = (self.debugger(cx))
            .map(|debugger| debugger.read(cx).settings.clone())
            .unwrap_or_default();
        let language = (self.active_editor(cx))
            .and_then(|editor| editor.read(cx).syntax().map(|s| s.language().name()));
        // Asked now, of the jdtls running for the root (D21b).
        let java_mains = self.java_main_classes(&root, cx);
        cx.background_spawn(async move {
            let java_mains = match java_mains {
                Some(mains) => mains.await,
                None => Vec::new(),
            };
            let (tasks, _) = task_defs::load(&*files, &root);
            let registry = launch::registry_with(&specs, &extension, &settings, login);
            let project = launch_defs::Project::new(&*files, &root, &registry)
                .with_tasks(&tasks)
                .with_active_language(language)
                .with_java_mains(&java_mains);
            let (configs, diagnostics) = launch_defs::load(&project);
            Listing {
                configs,
                diagnostics,
                tasks,
            }
        })
    }

    /// `debug.start`: continues a stopped session, else shows the
    /// configuration picker.
    pub(crate) fn debug_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let resumed = debugger.update(cx, |debugger, _| {
            let running = debugger.focused().filter(|running| running.live())?;
            let paused = matches!(
                running.state,
                SessionState::Stopped | SessionState::Uncertain
            );
            Some(paused && running.session.resume(Resume::Continue, None))
        });
        if resumed == Some(true) {
            return;
        }
        debugger.update(cx, |debugger, _| debugger.pending_args = None);
        let reading = self.read_launch_configs(cx);
        self.show_debug_picker(reading, window, cx);
    }

    /// `debug.stop`: ends the session the UI follows and its children, or
    /// gives up a start under way.
    pub(crate) fn debug_stop(&mut self, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let stopped = debugger.update(cx, |debugger, cx| {
            let gave_up = debugger.give_up_start(cx);
            debugger.stop_focused(cx) || gave_up
        });
        if !stopped {
            toast::show(cx, Toast::info(tr!("workbench-debug-not-running")));
        }
    }

    /// `debug.rerun_last`: resolves the configuration last started again,
    /// and starts it afresh.
    pub(crate) fn debug_rerun_last(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = (self.debugger(cx)).and_then(|debugger| debugger.read(cx).last.clone());
        match last {
            Some(name) => self.rerun_debug_named(name, window, cx),
            None => toast::show(cx, Toast::info(tr!("workbench-debug-none-run"))),
        }
    }

    /// Starts the root's launch configuration `name` afresh, as
    /// `debug.rerun_last` does, for a host that names it (the screenshot
    /// audit's debug toolbar scene): only in a trusted folder.
    pub fn start_debugging(
        &mut self,
        name: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.root_trusted() {
            return toast::show(cx, untrusted_toast());
        }
        self.start_named(name.into(), Some(Vec::new()), window, cx);
    }

    /// Reruns the configuration `name` afresh, once the list is read again,
    /// with the extra arguments its last fresh start had: a start of its
    /// own from the reading on.
    pub(crate) fn rerun_debug_named(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_named(name, None, window, cx);
    }

    /// Starts the configuration `name` afresh, once the list is read again:
    /// with the extra arguments `args`, or (`None`, a rerun) those its last
    /// fresh start had.
    fn start_named(
        &mut self,
        name: String,
        args: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let args = args.unwrap_or_else(|| {
            let extra = &debugger.read(cx).extra_args;
            extra.get(&name).cloned().unwrap_or_default()
        });
        let id = debugger.update(cx, |debugger, cx| {
            debugger.begin_start(&name, args.clone(), cx)
        });
        let reading = self.read_launch_configs(cx);
        let work = cx.spawn_in(window, async move |workbench, cx| {
            let listing = reading.await;
            let started = workbench.update_in(cx, |workbench, window, cx| {
                let Some(debugger) = workbench.debugger(cx) else {
                    return;
                };
                if !debugger.read(cx).is_starting(id) {
                    return;
                }
                let Listing { configs, tasks, .. } = listing;
                match configs.into_iter().find(|config| config.name == name) {
                    Some(config) => {
                        workbench.start_config(id, config, args, tasks, window, cx);
                    }
                    None => {
                        debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
                        let message = tr!("workbench-debug-config-gone", name = name.as_str());
                        toast::show(cx, Toast::error(message));
                    }
                }
            });
            started.ok();
        });
        debugger.update(cx, |debugger, _| debugger.keep_work(id, work));
    }

    /// `debug.show_log`: the session's protocol log, or the last one's, in
    /// a read-only tab.
    pub(crate) fn debug_show_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let debugger = debugger.read(cx);
        if debugger.sessions.is_empty() {
            return toast::show(cx, Toast::info(tr!("workbench-debug-none-run")));
        }
        let mut text = String::new();
        for entry in debugger.log() {
            text.push_str(&entry.to_string());
            text.push('\n');
        }
        let model = EditorModel::new(Buffer::from_file_contents(&text), None);
        let editor = self.pane().update(cx, |pane, cx| {
            let editor = pane.new_editor(model, cx);
            editor.update(cx, |editor, cx| {
                editor.set_read_only(true, cx);
                editor.set_tab_title(tr!("workbench-debug-log-title"), "debug.log", cx);
            });
            pane.add_item(Box::new(editor.clone()), cx);
            editor
        });
        window.focus(&editor.focus_handle(cx), cx);
    }

    /// Starts `config`, one of the root's, whose pre-launch task is one of
    /// `tasks`: only in a trusted folder, and only if it can start. Stops
    /// the session there is first. The arguments `debug.start_with_args`
    /// asked for, if it did, go after the configuration's. The debugger's
    /// start number, if it began one.
    pub(crate) fn start_debug_configuration(
        &mut self,
        config: LaunchConfig,
        tasks: Vec<ProjectTask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        let debugger = self.debugger(cx)?;
        let args = debugger.update(cx, |debugger, _| debugger.pending_args.take());
        if !self.root_trusted() {
            toast::show(cx, untrusted_toast());
            return None;
        }
        let args = args.unwrap_or_default();
        let id = debugger.update(cx, |debugger, cx| {
            debugger.begin_start(&config.name, args.clone(), cx)
        });
        self.start_config(id, config, args, tasks, window, cx);
        Some(id)
    }

    /// Gives up the debugger's start `id`, if it's still the one under way:
    /// a start that has begun but not launched (its adapter resolving)
    /// launches nothing after.
    pub(crate) fn give_up_debug_start(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(debugger) = self.debugger(cx) {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
        }
    }

    /// Start `id` of `config`, as read, with the extra arguments `args`
    /// after its own: its pre-launch step, then its launch. A launch file's
    /// configuration, and a tasks file's pre-launch task, start only as the
    /// user consented to them, asked first if they haven't
    /// ([`crate::run_consent`]).
    fn start_config(
        &mut self,
        id: u64,
        mut config: LaunchConfig,
        args: Vec<String>,
        tasks: Vec<ProjectTask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let give_up = |toast: Toast, cx: &mut Context<Self>| {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
            toast::show(cx, toast);
        };
        let Some(root) = self.root().map(canonical) else {
            return debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
        };
        if !self.root_trusted() {
            return give_up(untrusted_toast(), cx);
        }
        let cannot = |why: String| {
            let name = config.name.as_str();
            Toast::error(tr!("workbench-debug-cannot-start", name = name, why = why))
        };
        if !config.can_start() {
            return give_up(cannot(config.blockers.join("; ")), cx);
        }
        if config.request == Request::Attach(Some(Pid::Pick)) {
            return self.pick_attach_process(id, config, args, tasks, window, cx);
        }
        let roots = [root.as_path(), self.root().unwrap_or(&root)];
        let first = match &config.pre_launch {
            Some(PreLaunch::Task(label)) => tasks.iter().find(|task| task.label == *label),
            _ => None,
        };
        let subjects: Vec<_> = run_consent::launch_subject(&config, &roots)
            .into_iter()
            .chain(first.and_then(|task| run_consent::task_subject(task, &roots)))
            .collect();
        match run_consent::gate(&root, &subjects, cx) {
            Gate::Run => {}
            Gate::Refused(name) => return give_up(run_consent::refused_toast(&name), cx),
            Gate::Ask(question) => {
                return question.hold(window, cx, move |workbench, allowed, window, cx| {
                    let Some(debugger) = workbench.debugger(cx) else {
                        return;
                    };
                    if !debugger.read(cx).is_starting(id) {
                        return;
                    }
                    if allowed && workbench.root().map(canonical) == Some(root) {
                        workbench.start_config(id, config, args, tasks, window, cx);
                    } else {
                        debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
                    }
                });
            }
        }
        let ports = self.declare_ports(&config.name, &config.ports, cx);
        debugger.update(cx, |debugger, _| debugger.ports = ports);
        config.args.extend(args);
        let (task, bin) = match &config.pre_launch {
            None => return self.launch_debug(id, config, None, cx),
            Some(PreLaunch::Task(label)) => {
                match tasks.into_iter().find(|task| task.label == *label) {
                    Some(task) => (task, None),
                    None => {
                        let why = tr!(
                            "workbench-debug-launch-task-not-found",
                            task = label.as_str()
                        );
                        return give_up(cannot(why.into()), cx);
                    }
                }
            }
            Some(PreLaunch::CargoBuild(argv)) => {
                let bin = match &config.program {
                    Some(Program::CargoArtifact { bin }) => Some(bin.clone()),
                    _ => None,
                };
                (cargo_build_task(argv, &root), bin)
            }
        };
        let label = task.label.clone();
        // A cargo build's artifact messages; nothing of another task's.
        let keep: fn(&str) -> bool = match bin {
            Some(_) => launch::is_artifact_message,
            None => |_| false,
        };
        let started = self.run_task_reading(
            task,
            keep,
            Box::new(move |workbench, exit, cx| {
                workbench.pre_launch_done(id, config, label, bin, exit, cx);
            }),
            window,
            cx,
        );
        if !started {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
        }
    }

    /// Shows the process picker for start `id` of `config`, an attach whose
    /// pid is a pick, once the picker it may have been started from has
    /// gone: a process picked carries the start on, attaching to it, and
    /// the picker dismissed gives the start up.
    fn pick_attach_process(
        &mut self,
        id: u64,
        config: LaunchConfig,
        args: Vec<String>,
        tasks: Vec<ProjectTask>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workbench = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let Some(this) = workbench.upgrade() else {
                return;
            };
            let picked = workbench.clone();
            let on_pick = move |pid: u32, window: &mut Window, cx: &mut App| {
                let config = LaunchConfig {
                    request: Request::Attach(Some(Pid::Id(pid))),
                    ..config
                };
                let started = picked.update(cx, |workbench, cx| {
                    let starting = (workbench.debugger(cx))
                        .is_some_and(|debugger| debugger.read(cx).is_starting(id));
                    if starting {
                        workbench.start_config(id, config, args, tasks, window, cx);
                    }
                });
                started.ok();
            };
            let dismissed = workbench.clone();
            let on_dismiss = move |_: &mut Window, cx: &mut App| {
                let given_up = dismissed.update(cx, |workbench, cx| {
                    if let Some(debugger) = workbench.debugger(cx) {
                        debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
                    }
                });
                given_up.ok();
            };
            this.update(cx, |workbench, cx| {
                let starting = (workbench.debugger(cx))
                    .is_some_and(|debugger| debugger.read(cx).is_starting(id));
                if starting {
                    workbench.show_process_picker(on_pick, on_dismiss, window, cx);
                }
            });
        });
    }

    /// The pre-launch task `label` of start `id` exited, or (`None`) its tab
    /// closed or reran first: the session starts only if it exited 0 (and,
    /// for a cargo build of `bin`, named the program).
    fn pre_launch_done(
        &mut self,
        id: u64,
        config: LaunchConfig,
        label: String,
        bin: Option<String>,
        exit: Option<TaskExit>,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        if !debugger.read(cx).is_starting(id) {
            return;
        }
        let fail = |message: Option<gpui::SharedString>, cx: &mut Context<Self>| {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
            if let Some(message) = message {
                toast::show(cx, Toast::error(message));
            }
        };
        let Some(exit) = exit else {
            return fail(None, cx);
        };
        if exit.code != Some(0) {
            let message = tr!("workbench-debug-pre-launch-failed", label = label.as_str());
            return fail(Some(message), cx);
        }
        let program = match &bin {
            Some(bin) => match launch::cargo_artifact(&exit.lines.join("\n"), bin) {
                Some(program) => Some(program),
                None => {
                    let message = tr!("workbench-debug-cargo-no-artifact", bin = bin.as_str());
                    return fail(Some(message), cx);
                }
            },
            None => None,
        };
        self.launch_debug(id, config, program, cx);
    }

    /// Resolves start `id`'s `config` off the main thread, then starts its
    /// session, if the start is still current and the folder still trusted.
    fn launch_debug(
        &mut self,
        id: u64,
        config: LaunchConfig,
        program: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let Some(root) = self.root().map(canonical) else {
            return debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
        };
        if !self.root_trusted() {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
            return toast::show(cx, untrusted_toast());
        }
        let host = debug_host(cx);
        let active = (self.active_editor(cx)).and_then(|editor| {
            let editor = editor.read(cx);
            let path = editor.model().path()?.to_owned();
            let head = editor.model().primary_selection().head();
            let line = editor.model().text().offset_to_point(head).row as usize + 1;
            Some(ActiveFile { path, line })
        });
        let values = Values {
            workspace_folder: root.clone(),
            active,
            user_home: std::env::var_os("HOME").map(PathBuf::from),
            env: std::env::vars().collect(),
        };
        // A java configuration asks jdtls for its main class, classpath and
        // java-debug's port first (D21b).
        // An extension's adapter named java, granted, replaces the
        // built-in, so isn't started through jdtls; a host's own comes
        // before it.
        let extension = crate::debug_consent::handed_adapters(cx);
        let replaced = extension.names(fe_dap::registry::JAVA)
            && !(host.specs.iter()).any(|spec| spec.name == fe_dap::registry::JAVA);
        let java = match crate::debug_java::is_java(&config, &host.specs) && !replaced {
            true => match self.java_start(&root, &config, &values, cx) {
                Ok(java) => Some(java),
                Err(why) => {
                    debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
                    let message = tr!("workbench-debug-cant-start", name = config.name.as_str());
                    return toast::show(cx, Toast::error(message).detail(why));
                }
            },
            false => None,
        };
        let settings = debugger.read(cx).settings.clone();
        let resolve = launch::Resolve {
            config: config.clone(),
            root: root.clone(),
            values,
            program,
            specs: host.specs.clone(),
            login: host.login.clone(),
            settings: settings.clone(),
            // Taken just before the launch.
            breakpoints: BTreeMap::new(),
        };
        let remote = matches!(
            self.location,
            Some(fe_config::recent::ProjectLocation::Remote { .. })
        );
        let resolving = cx.background_spawn(async move {
            let java = match java {
                Some(java) => Some(java.run().await?),
                None => None,
            };
            launch::session_options_on(resolve, &extension, java, remote)
        });
        let attach = match config.request {
            Request::Attach(Some(Pid::Id(pid))) => Some(pid),
            Request::Attach(_) | Request::Launch => None,
        };
        #[cfg(test)]
        let hold = (cx.has_global::<AdapterHolds>())
            .then(|| cx.global_mut::<AdapterHolds>().0.pop_front())
            .flatten();
        let work = cx.spawn(async move |workbench, cx| {
            let options = resolving.await;
            #[cfg(test)]
            if let Some((hold, reached)) = hold {
                reached.try_send(()).ok();
                hold.recv().await.ok();
            }
            let resolved = Resolved {
                id,
                name: config.name,
                attach,
                root,
                options,
                host,
                settings,
            };
            workbench
                .update(cx, |workbench, cx| workbench.session_resolved(resolved, cx))
                .ok();
        });
        debugger.update(cx, |debugger, _| debugger.keep_work(id, work));
    }

    /// A start's configuration resolved: starts its session, if the start
    /// is still the one under way and the folder still trusted.
    fn session_resolved(&mut self, resolved: Resolved, cx: &mut Context<Self>) {
        let Resolved {
            id,
            name,
            attach,
            root,
            options,
            host,
            settings,
        } = resolved;
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        if !debugger.read(cx).is_starting(id) {
            return;
        }
        let give_up = |toast: Toast, cx: &mut Context<Self>| {
            debugger.update(cx, |debugger, cx| debugger.give_up(id, cx));
            toast::show(cx, toast);
        };
        let (options, consented) = match options {
            Ok(options) => options,
            Err(why) => {
                let message = tr!("workbench-debug-cant-start", name = name.as_str());
                return give_up(Toast::error(message).detail(why), cx);
            }
        };
        // The live check, just before the launch.
        if !self.root_trusted() || self.root().map(canonical).as_ref() != Some(&root) {
            return give_up(untrusted_toast(), cx);
        }
        let running = self.launch_session(
            id,
            None,
            name.clone(),
            root,
            BTreeMap::new(),
            options,
            consented,
            host,
            &settings,
            cx,
        );
        let running = match running {
            Ok(running) => Running { attach, ..running },
            Err(error) => {
                let message = tr!("workbench-debug-cant-start", name = name.as_str());
                return give_up(Toast::error(message).detail(error.to_string()), cx);
            }
        };
        debugger.update(cx, |debugger, cx| {
            // The start becomes the session: no StartGivenUp. It replaces
            // the sessions there were, stopped as it began.
            debugger.starting = None;
            debugger.sessions = vec![running];
            debugger.focused = Some(id);
            cx.emit(DebuggerEvent::State(SessionState::Launching));
        });
    }

    /// What the window's adapters launch with: in a remote window, a
    /// launcher over its host's link, whatever the app's host says; else
    /// the host's.
    pub(crate) fn adapter_launcher(
        &self,
        host: &DebugHost,
        settings: &DebugSettings,
        _cx: &App,
    ) -> Arc<dyn AdapterLauncher> {
        #[cfg(unix)]
        if let Some(launcher) = (self.location.as_ref()).and_then(|location| {
            let connect = Duration::from_millis(settings.timeouts.connect.max(1));
            crate::remote_window::adapter_launcher(location, connect, _cx)
        }) {
            return launcher;
        }
        host.launcher(settings)
    }

    /// Starts session `id` from `options`, a child of `parent` if it has
    /// one, counting the store's changes on from `changes`: with the exception filters chosen for its adapter, and the
    /// root's breakpoints as the store has them now and followed from now
    /// on, its events handed to the workbench.
    #[allow(clippy::too_many_arguments)]
    fn launch_session(
        &mut self,
        id: u64,
        parent: Option<u64>,
        name: String,
        root: PathBuf,
        changes: BTreeMap<PathBuf, u64>,
        mut options: SessionOptions,
        consented: Option<AdapterSpec>,
        host: DebugHost,
        settings: &DebugSettings,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Running> {
        let debugger = self.debugger(cx).ok_or(std::io::ErrorKind::NotFound)?;
        // The exception filters chosen for its adapter, if any were.
        let chosen = (debugger.read(cx).chosen_filters)
            .get(&options.adapter.name)
            .cloned();
        options.exception_filters = chosen.or(options.exception_filters.take());
        // The store as it is now, and followed from now on.
        let store = self.breakpoint_store(cx);
        if let Some(store) = &store {
            options.breakpoints = store_breakpoints(store.read(cx));
        }
        let sent = (options.breakpoints.iter())
            .map(|(path, breakpoints)| {
                let lines = breakpoints.iter().map(|b| b.line as u32).collect();
                let path = PathBuf::from(path);
                let change = changes.get(&path).copied().unwrap_or(0);
                let send = FileSend {
                    generation: 0,
                    lines,
                    change,
                };
                (path, send)
            })
            .collect();
        let adapter = options.adapter.clone();
        let adapter_name = adapter.name.clone();
        let (events, mut received) = mpsc::unbounded();
        // Every launch of an extension's adapter, a relaunch too, held to
        // its grant then.
        let held = consented
            .clone()
            .map(|contributed| crate::debug_consent::Held {
                contributed,
                resolved: adapter.clone(),
            });
        let launcher =
            crate::debug_consent::gate(cx, self.adapter_launcher(&host, settings, cx), held);
        let session = Session::start(options, launcher, host.clock.clone(), {
            move |event| {
                let _ = events.unbounded_send(event);
            }
        })?;
        let window = debugger.read(cx).window;
        let pump = cx.spawn(async move |workbench, cx| {
            while let Some(event) = received.next().await {
                let handled = cx.update_window(window, |_, window, cx| {
                    workbench.update(cx, |workbench, cx| {
                        workbench.debug_event(id, event, &adapter, &host, window, cx)
                    })
                });
                if !matches!(handled, Ok(Ok(()))) {
                    return;
                }
            }
        });
        let subscription = store.as_ref().map(|store| {
            cx.subscribe(store, move |workbench, _, event: &BreakpointEvent, cx| {
                workbench.debug_breakpoints_changed(id, event, cx);
            })
        });
        Ok(Running {
            id,
            parent,
            name,
            // Set by the start, for an attach.
            attach: None,
            adapter: adapter_name,
            consented,
            root,
            session,
            state: SessionState::Launching,
            stopping: false,
            stop: None,
            verification: BTreeMap::new(),
            sent,
            one_shot: None,
            unconfirmed: BTreeSet::new(),
            next_send: 1,
            answered: BTreeMap::new(),
            changes,
            pending: BTreeSet::new(),
            unstarted: Vec::new(),
            seen_epoch: Epoch::default(),
            navigation: None,
            _pump: pump,
            _store: subscription,
            store,
        })
    }

    /// Session `parent`'s adapter asks for a child session
    /// (`startDebugging`, D23): it starts beside it, with the root's
    /// breakpoints, while `parent` is live and the folder trusted, and the
    /// adapter is answered once it has. It's named by its configuration's
    /// `name`, else as its parent's child.
    fn start_child(
        &mut self,
        parent: u64,
        options: SessionOptions,
        reply: ChildReply,
        host: &DebugHost,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return reply.failed(tr!("workbench-debug-session-over"));
        };
        let live = (debugger.read(cx).running(parent))
            .filter(|running| running.live())
            .map(|running| {
                let changes = running.changes.clone();
                let consented = running.consented.clone();
                (
                    running.name.clone(),
                    running.root.clone(),
                    changes,
                    consented,
                )
            });
        let Some((parent_name, root, changes, consented)) = live else {
            return reply.failed(tr!("workbench-debug-session-over"));
        };
        if !self.root_trusted() || self.root().map(canonical).as_ref() != Some(&root) {
            return reply.failed(tr!("workbench-debug-untrusted"));
        }
        let name = (options.arguments.get("name"))
            .and_then(|name| name.as_str())
            .filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let name = tr!(
                    "workbench-debug-child-session",
                    parent = parent_name.as_str()
                );
                name.to_string()
            });
        let (id, settings) = debugger.update(cx, |debugger, _| {
            debugger.next_id += 1;
            (debugger.next_id, debugger.settings.clone())
        });
        let host = host.clone();
        let running = self.launch_session(
            id,
            Some(parent),
            name,
            root,
            changes,
            options,
            consented,
            host,
            &settings,
            cx,
        );
        let running = match running {
            Ok(running) => running,
            Err(error) => return reply.failed(error.to_string()),
        };
        reply.started();
        debugger.update(cx, |debugger, cx| {
            debugger.sessions.push(running);
            cx.notify();
        });
    }

    /// Stops the session, and gives up any start under way: the folder was
    /// untrusted, or the root changed.
    fn end_debugging(&mut self, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        debugger.update(cx, |debugger, cx| {
            debugger.give_up_start(cx);
            debugger.stop_all(cx);
        });
    }

    /// An event of session `id`, on the main thread.
    fn debug_event(
        &mut self,
        id: u64,
        event: DapEvent,
        adapter: &AdapterSpec,
        host: &DebugHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        if debugger.read(cx).running(id).is_none() {
            match event {
                DapEvent::RunInTerminal { reply, .. } => {
                    reply.failed(tr!("workbench-debug-session-over"))
                }
                DapEvent::StartDebugging { reply, .. } => {
                    reply.failed(tr!("workbench-debug-session-over"))
                }
                _ => {}
            }
            return;
        }
        // Retired before the event, which may be the new stop's frames, and
        // after it; told once, with the state as it now is, unless the event
        // told the state itself.
        let told = matches!(event, DapEvent::State(_));
        let stopped = matches!(
            event,
            DapEvent::Stopped(_) | DapEvent::State(SessionState::Stopped)
        );
        let retired = self.note_epoch(id, cx);
        self.handle_dap_event(id, event, adapter, host, window, cx);
        let retired = self.note_epoch(id, cx) || retired;
        if stopped {
            self.retire_one_shot(id, cx);
        }
        if retired && !told {
            debugger.update(cx, |debugger, cx| {
                if let Some(running) = debugger.running(id) {
                    debugger.tell(id, DebuggerEvent::State(running.state.clone()), cx);
                }
            });
        }
    }

    /// Whether session `id`'s stop epoch moved on since it was last seen: a
    /// new stop, a resume, a partial continue or the shown thread's exit
    /// (fe-dap's retained stops, which stay Stopped). Then the last stop's
    /// place, and any opening of its file, is over: whether it was.
    fn note_epoch(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(debugger) = self.debugger(cx) else {
            return false;
        };
        debugger.update(cx, |debugger, _| {
            let Some(running) = debugger.current(id) else {
                return false;
            };
            let epoch = running.session.epoch();
            if epoch == running.seen_epoch {
                return false;
            }
            running.seen_epoch = epoch;
            running.navigation = None;
            if running
                .stop
                .as_ref()
                .is_some_and(|stop| stop.epoch != epoch)
            {
                running.stop = None;
            }
            true
        })
    }

    fn handle_dap_event(
        &mut self,
        id: u64,
        event: DapEvent,
        adapter: &AdapterSpec,
        host: &DebugHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        match event {
            DapEvent::State(state) => self.debug_state(id, state, adapter, host, cx),
            DapEvent::Configured => {
                debugger.update(cx, |_, cx| cx.emit(DebuggerEvent::Configured));
            }
            DapEvent::Breakpoints { path, breakpoints } => {
                self.session_sent_breakpoints(id, PathBuf::from(path), breakpoints, cx);
            }
            DapEvent::Breakpoint(body) => debugger.update(cx, |debugger, cx| {
                if let Some(path) = debugger.current(id).and_then(|r| r.breakpoint_event(body)) {
                    debugger.tell(id, DebuggerEvent::Breakpoints(path), cx);
                }
            }),
            DapEvent::Frames {
                epoch,
                thread_id,
                frames,
                ..
            } => self.debug_frames(id, epoch, thread_id, frames, window, cx),
            DapEvent::Output(body) => {
                debugger.update(cx, |debugger, cx| match debugger.focused == Some(id) {
                    true => cx.emit(DebuggerEvent::Output(body)),
                    false => cx.emit(SessionsEvent::Output {
                        id,
                        body: Box::new(body),
                    }),
                })
            }
            DapEvent::Failed(error) => self.request_failed(id, &error, cx),
            DapEvent::RunInTerminal {
                args,
                cwd,
                env,
                reply,
                ..
            } => {
                let debuggee = Debuggee {
                    name: String::new(),
                    argv: args,
                    cwd: PathBuf::from(cwd),
                    env,
                };
                self.run_debuggee(id, debuggee, reply, window, cx);
            }
            DapEvent::StartDebugging { options, reply } => {
                self.start_child(id, *options, reply, host, cx);
            }
            _ => {}
        }
    }

    /// Says a request of session `id` failed while the session carries on,
    /// unless the failure changed nothing.
    fn request_failed(&mut self, id: u64, error: &RequestError, cx: &mut Context<Self>) {
        log::warn!("debug session: {error}");
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let name = (debugger.read(cx).running(id))
            .filter(|running| running.live())
            .map(|running| running.name.clone());
        let Some(name) = name else {
            return;
        };
        if worth_saying(error) {
            let message = tr!("workbench-debug-request-failed", name = name.as_str());
            toast::show(cx, Toast::warning(message).detail(error.to_string()));
        }
    }

    /// Session `id` moved to `state`. It's told, and announced, while the
    /// UI follows it; a stop while the session followed isn't stopped has
    /// the UI follow it from then on (D23). Its children are stopped once
    /// it ends, and a child that ended goes, the UI following its parent
    /// instead if it followed it.
    fn debug_state(
        &mut self,
        id: u64,
        state: SessionState,
        adapter: &AdapterSpec,
        host: &DebugHost,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let changed = debugger.update(cx, |debugger, cx| {
            let running = debugger.current(id)?;
            let was = std::mem::replace(&mut running.state, state.clone());
            if state != SessionState::Stopped {
                running.stop = None;
                running.navigation = None;
            }
            let flush = if running.configured() {
                std::mem::take(&mut running.pending).into_iter().collect()
            } else {
                Vec::new()
            };
            let mut unstarted = Vec::new();
            if state.is_ended() {
                running._store = None;
                running.one_shot = None;
                running.pending.clear();
                unstarted = std::mem::take(&mut running.unstarted);
            }
            let (name, parent, attach) = (running.name.clone(), running.parent, running.attach);
            // A child we stopped may lose its adapter as it goes (its
            // parent's, over TCP): that's no news.
            let quiet = parent.is_some() && running.stopping;
            debugger.close_tabs(unstarted, cx);
            debugger.release_ports();
            let focused = debugger.focused == Some(id);
            let follow = state == SessionState::Stopped
                && !focused
                && (debugger.focused()).is_none_or(|followed| {
                    !followed.live() || followed.state != SessionState::Stopped
                });
            // Its children go with it: as it ends, and as it restarts,
            // which launches its adapter afresh or has it start the
            // program again, asking for children anew.
            let restarting = matches!(state, SessionState::Restarting)
                || (state == SessionState::Launching && was != SessionState::Launching);
            if state.is_ended() || restarting {
                for child in debugger.tree(id).into_iter().skip(1) {
                    debugger.stop_one(child, cx);
                }
            }
            match parent {
                // A child that ended goes: the UI follows its parent, or
                // the nearest of its ancestors still live, instead.
                Some(parent) if state.is_ended() => {
                    if focused && let Some(to) = debugger.fallback(parent) {
                        debugger.focus_session(to, cx);
                    }
                    // Not from within its own events' pump.
                    let this = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        this.update(cx, |debugger, cx| debugger.retire(id, cx)).ok();
                    });
                }
                _ if follow => {
                    debugger.focus_session(id, cx);
                }
                _ => debugger.tell(id, DebuggerEvent::State(state.clone()), cx),
            }
            Some((was, flush, name, attach, focused || follow, quiet))
        });
        let Some((was, flush, name, attach, focused, quiet)) = changed else {
            return;
        };
        for path in flush {
            self.send_breakpoints(id, &path, cx);
        }
        // A restart that launched the program afresh configured it with the
        // filters it started with: the ones chosen since go again.
        let restarted = was == SessionState::Restarting
            && matches!(state, SessionState::Running | SessionState::Stopped);
        if restarted {
            debugger.update(cx, |debugger, cx| debugger.send_exception_filters(id, cx));
        }
        match &state {
            SessionState::Running if was != SessionState::Running && focused => {
                announce(cx, tr!("workbench-debug-running"));
            }
            SessionState::Ended(ended) if !was.is_ended() => {
                if focused {
                    announce(cx, tr!("workbench-debug-session-ended"));
                }
                match &ended.reason {
                    EndReason::Failed(error) => match self.link_lost_host(error) {
                        Some(lost) => toast::show(
                            cx,
                            Toast::error(tr!("workbench-debug-connection-lost", host = lost)),
                        ),
                        None => self.debug_failed(&name, attach, error, adapter, host, cx),
                    },
                    EndReason::AdapterExited(_) if quiet => {}
                    EndReason::AdapterExited(_) => {
                        let message = tr!(
                            "workbench-debug-adapter-exited",
                            adapter = adapter.name.as_str()
                        );
                        toast::show(cx, Toast::error(message));
                    }
                    EndReason::Finished | EndReason::Stopped => {}
                }
            }
            _ => {}
        }
    }

    /// The remote host this window is on, if `error` is its adapter's
    /// stream ending with the link lost: a gap, or a relay that dropped
    /// (D § 7, *Debug adapter*).
    fn link_lost_host(&self, error: &SessionError) -> Option<String> {
        #[cfg(unix)]
        if let (
            Some(fe_config::recent::ProjectLocation::Remote { host, .. }),
            SessionError::Transport(why),
        ) = (&self.location, error)
            && why.contains(fe_remote_client::RemoteAdapterLauncher::LINK_LOST)
        {
            return Some(host.to_string());
        }
        let _ = error;
        None
    }

    /// Says why the session `name` failed: in Tenmoku's words for a ptrace
    /// or signing refusal, an attach's to process `attach`.
    #[allow(clippy::too_many_arguments)]
    fn debug_failed(
        &mut self,
        name: &str,
        attach: Option<u32>,
        error: &SessionError,
        adapter: &AdapterSpec,
        host: &DebugHost,
        cx: &mut Context<Self>,
    ) {
        let said = match error {
            SessionError::Launch(why) => Some(why.as_str()),
            SessionError::StartFailed(Some(why)) | SessionError::InitializeFailed(Some(why)) => {
                Some(why.as_str())
            }
            _ => None,
        };
        let scope = host.ptrace_scope.clone();
        let refusal = said.and_then(|said| match attach {
            Some(pid) => launch::attach_refusal(said, adapter, host.os, pid, || scope()),
            None => launch::refusal(said, adapter, host.os, || scope()),
        });
        let message = tr!("workbench-debug-session-failed", name = name);
        let toast = match refusal {
            Some(refusal) => Toast::error(refusal.message()).detail(error.to_string()),
            None => Toast::error(message).detail(error.to_string()),
        };
        toast::show(cx, toast);
    }

    /// A stop's first frames: kept as the session's place, if the stop is
    /// still its; and while the UI follows it, told, its file opened at
    /// its row and said.
    fn debug_frames(
        &mut self,
        id: u64,
        epoch: Epoch,
        thread_id: i64,
        frames: Vec<StackFrame>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let Some(frame) = frames.into_iter().next() else {
            return;
        };
        let line = u32::try_from(frame.line.max(1)).unwrap_or(1);
        let path = (frame.source.as_ref())
            .and_then(|source| source.path.as_deref())
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let location = StopLocation {
            epoch,
            thread_id,
            frame,
            path: path.clone(),
            row: line - 1,
        };
        let shown = debugger.update(cx, |debugger, cx| {
            let running = debugger.current(id).filter(|running| running.live())?;
            if running.session.epoch() != epoch || running.state != SessionState::Stopped {
                return None;
            }
            running.stop = Some(location.clone());
            let focused = debugger.focused == Some(id);
            debugger.tell(id, DebuggerEvent::Stopped(location), cx);
            focused.then_some(())
        });
        if shown.is_none() {
            return;
        }
        if let Some(path) = path {
            self.show_stop(id, epoch, path, line, None, window, cx);
        }
        announce(cx, tr!("workbench-debug-stopped-at-line", line = line));
    }

    /// Opens `path` with the caret on 1-based `line` for session `id`'s stop
    /// at `epoch`: at once if it's in a tab, else once it's read off the
    /// main thread, and then only if that stop is still the session's. The
    /// read goes with the stop ([`Running::navigation`]).
    ///
    /// With `keep`, focus goes back there once the file is shown: a frame
    /// selected in the call stack leaves the keys in it.
    #[allow(clippy::too_many_arguments)]
    fn show_stop(
        &mut self,
        id: u64,
        epoch: Epoch,
        path: PathBuf,
        line: u32,
        keep: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A Save As holding the file: the stop opens it once that's let go,
        // if it's still current, so the saving buffer is the one shown.
        let saving = crate::open::any_reserved()
            .then(|| {
                let identity = crate::open::file_identity(&path);
                crate::open::reserved(&path, identity.as_deref())
            })
            .flatten()
            .map(|(_, over)| over);
        if saving.is_none() && self.pane().read(cx).position(&path).is_some() {
            self.open_document_at(path, Some(line), None, window, cx)
                .detach();
            if let Some(keep) = keep {
                window.focus(&keep, cx);
            }
            return;
        }
        #[cfg(test)]
        let gate = cx.try_global::<StopOpenGate>().map(|gate| gate.0.clone());
        let read = saving.is_none().then(|| {
            cx.background_spawn({
                let path = path.clone();
                async move {
                    #[cfg(test)]
                    if let Some(gate) = gate {
                        gate.recv().await.ok();
                    }
                    crate::loader::open(path)
                }
            })
        });
        let navigation = cx.spawn_in(window, async move |workbench, cx| {
            if let Some(over) = saving {
                over.recv().await.ok();
            }
            let result = match read {
                Some(read) => Some(read.await),
                None => None,
            };
            let landed = workbench.update_in(cx, |workbench, window, cx| {
                if !workbench.stop_is_current(id, epoch, cx) {
                    return;
                }
                let pane = workbench.pane().clone();
                if pane.read(cx).position(&path).is_none() {
                    let Some(result) = result else {
                        // The Save As is over and left no tab of the file:
                        // read it now, as the stop's own navigation.
                        return workbench.show_stop(id, epoch, path, line, keep, window, cx);
                    };
                    // The read lands now, in the tab it opens.
                    pane.update(cx, |pane, cx| {
                        pane.open_at(path.clone(), None, window, cx);
                        pane.file_read(path.clone(), result, window, cx);
                    });
                    // A failed read opens no tab, and the stop's caret goes
                    // nowhere: no read again outside the stop's guard.
                    if pane.read(cx).position(&path).is_none() {
                        return;
                    }
                }
                (workbench.open_document_at(path, Some(line), None, window, cx)).detach();
                if let Some(keep) = keep {
                    window.focus(&keep, cx);
                }
            });
            landed.ok();
        });
        if let Some(debugger) = self.debugger(cx) {
            debugger.update(cx, |debugger, _| {
                if let Some(running) = debugger.current(id) {
                    running.navigation = Some(navigation);
                }
            });
        }
    }

    /// A frame of the stop at `epoch` that the call stack selected (D9),
    /// if that stop is still the session's: gives up the opening of the
    /// frame selected before, if it's still under way, then opens `path`, if
    /// the frame has one, with the caret on 1-based `line`, as the stop
    /// opened its own, the read going with the stop.
    ///
    /// With `keep`, focus goes back there once the file is shown.
    pub(crate) fn show_debug_frame(
        &mut self,
        epoch: Epoch,
        path: Option<PathBuf>,
        line: u32,
        keep: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let Some(id) = debugger.read(cx).focused else {
            return;
        };
        if !self.stop_is_current(id, epoch, cx) {
            return;
        }
        debugger.update(cx, |debugger, _| {
            if let Some(running) = debugger.current(id) {
                running.navigation = None;
            }
        });
        if let Some(path) = path {
            self.show_stop(id, epoch, path, line, keep, window, cx);
        }
    }

    /// Whether session `id` is the one the UI follows, live and stopped at
    /// `epoch`, its place shown.
    fn stop_is_current(&self, id: u64, epoch: Epoch, cx: &Context<Self>) -> bool {
        let Some(debugger) = self.debugger(cx) else {
            return false;
        };
        let debugger = debugger.read(cx);
        (debugger.focused()).is_some_and(|running| {
            running.id == id
                && running.live()
                && running.state == SessionState::Stopped
                && running.session.epoch() == epoch
                && running
                    .stop
                    .as_ref()
                    .is_some_and(|stop| stop.epoch == epoch)
        })
    }

    /// Runs what session `id`'s adapter asks for in the configuration's
    /// tab, and answers with its process id once it has started. Refused
    /// unless the session is live, in this root, and the root trusted; and
    /// given up, its tab closed, if the session stops or the program
    /// doesn't start within [`TERMINAL_START`].
    fn run_debuggee(
        &mut self,
        id: u64,
        mut debuggee: Debuggee,
        reply: TerminalReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return reply.failed(tr!("workbench-debug-session-over"));
        };
        let live = (debugger.read(cx).running(id))
            .filter(|running| running.live())
            .map(|running| (running.name.clone(), running.root.clone()));
        let Some((name, root)) = live else {
            return reply.failed(tr!("workbench-debug-session-over"));
        };
        // Only a trusted folder's session can ask, but trust is live.
        if !self.root_trusted() || self.root().map(canonical).as_ref() != Some(&root) {
            return reply.failed(tr!("workbench-debug-untrusted"));
        }
        debuggee.name = name;
        if !debuggee.cwd.is_absolute() {
            debuggee.cwd = root.join(&debuggee.cwd);
        }
        let terminal = self.terminal().clone();
        let view = terminal.update(cx, |terminal, cx| {
            terminal.add_debuggee(&debuggee, window, cx)
        });
        let view = match view {
            Ok(view) => view,
            Err(error) => return reply.failed(error.to_string()),
        };
        let view_id = view.entity_id();
        debugger.update(cx, |debugger, _| {
            if let Some(running) = debugger.current(id) {
                running.unstarted.push(view_id);
            }
        });
        self.show_terminal_dock(window, cx);
        let timer = cx.background_executor().clone();
        let (terminal, view) = (terminal.downgrade(), view.downgrade());
        cx.spawn(async move |workbench, cx| {
            let tick = Duration::from_millis(20);
            let mut waited = Duration::ZERO;
            loop {
                let checked = workbench.update(cx, |workbench, cx| {
                    let debugger = workbench.debugger(cx)?;
                    let live =
                        (debugger.read(cx).running(id)).is_some_and(|running| running.live());
                    let tab = terminal.upgrade().zip(view.upgrade());
                    // Whether its process has started, live session or not:
                    // a started one keeps its tab.
                    let pid = (tab.as_ref())
                        .and_then(|(terminal, view)| terminal.read(cx).started_pid(view, cx));
                    match pid {
                        Some(pid) => {
                            debugger.update(cx, |debugger, _| {
                                if let Some(running) = debugger.current(id) {
                                    running.unstarted.retain(|unstarted| *unstarted != view_id);
                                }
                            });
                            // The adapter is told only while it's the live
                            // session's.
                            Some(if live { Ok(pid) } else { Err(()) })
                        }
                        None if live && tab.is_some() && waited < TERMINAL_START => None,
                        None => {
                            // Given up: the tab mustn't start it later, if
                            // it still hasn't once the close runs.
                            debugger.update(cx, |debugger, cx| {
                                if let Some(running) = debugger.current(id) {
                                    running.unstarted.retain(|unstarted| *unstarted != view_id);
                                }
                                debugger.close_tabs(vec![view_id], cx);
                            });
                            Some(Err(()))
                        }
                    }
                });
                match checked {
                    Ok(Some(Ok(pid))) => {
                        return reply.started(TerminalStarted {
                            process_id: pid.map(i64::from),
                            shell_process_id: None,
                        });
                    }
                    Ok(None) => {}
                    _ => return reply.failed(tr!("workbench-debug-terminal-didnt-start")),
                }
                timer.timer(tick).await;
                waited += tick;
            }
        })
        .detach();
    }

    /// The store said a file's breakpoints changed: session `id` sends the
    /// file's set again, once configured, unless only unsaved rows moved.
    fn debug_breakpoints_changed(
        &mut self,
        id: u64,
        event: &BreakpointEvent,
        cx: &mut Context<Self>,
    ) {
        let path = match event {
            BreakpointEvent::Changed(path) | BreakpointEvent::Saved(path) => path.clone(),
            BreakpointEvent::Moved(_) => return,
        };
        if let Some(debugger) = self.debugger(cx) {
            debugger.update(cx, |debugger, _| {
                if let Some(running) = debugger.current(id) {
                    *running.changes.entry(path.clone()).or_default() += 1;
                }
            });
        }
        self.breakpoints_due(id, path, cx);
    }

    /// Sends the file at `path`'s breakpoints to session `id` now if it's
    /// configured, else once it is.
    fn breakpoints_due(&mut self, id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let now = debugger.update(cx, |debugger, _| {
            let running = debugger.current(id).filter(|running| running.live())?;
            if running.configured() {
                return Some(true);
            }
            running.pending.insert(path.clone());
            Some(false)
        });
        if now == Some(true) {
            self.send_breakpoints(id, &path, cx);
        }
    }

    /// The session's own `setBreakpoints` for `path` was answered: as it
    /// configured, the set it started with; after a send of the host's (a
    /// restart sending its first set again), a stale one, which the store's
    /// set replaces.
    fn session_sent_breakpoints(
        &mut self,
        id: u64,
        path: PathBuf,
        breakpoints: Vec<AdapterBreakpoint>,
        cx: &mut Context<Self>,
    ) {
        let Some(debugger) = self.debugger(cx) else {
            return;
        };
        let stale = debugger.update(cx, |debugger, cx| {
            let running = debugger.current(id)?;
            let (lines, change) = match running.sent.get(&path) {
                Some(send) if send.generation == 0 => (send.lines.clone(), send.change),
                None => (Vec::new(), running.changes.get(&path).copied().unwrap_or(0)),
                Some(_) => return Some(true),
            };
            running.verify(path.clone(), change, &lines, breakpoints);
            debugger.tell(id, DebuggerEvent::Breakpoints(path.clone()), cx);
            Some(false)
        });
        if stale == Some(true) {
            self.breakpoints_due(id, path, cx);
        }
    }

    /// Sends the file at `path`'s enabled breakpoints to session `id`, and
    /// keeps what the adapter says of them, if no later send has gone.
    fn send_breakpoints(&mut self, id: u64, path: &Path, cx: &mut Context<Self>) {
        self.send_breakpoints_then(id, path, None, cx);
    }

    /// [`Workbench::send_breakpoints`], then `then` with whether the adapter
    /// answered the request (whatever it said of each breakpoint): unless
    /// nothing was sent, as the session isn't live, which is the answer.
    fn send_breakpoints_then(
        &mut self,
        id: u64,
        path: &Path,
        then: Option<SentThen>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(debugger) = self.debugger(cx) else {
            return false;
        };
        let pending = debugger.update(cx, |debugger, cx| {
            let running = debugger.current(id).filter(|running| running.live())?;
            let store = running.store.clone()?;
            let mut breakpoints = source_breakpoints(&store.read(cx).enabled(path));
            let mut lines: Vec<u32> = breakpoints.iter().map(|b| b.line as u32).collect();
            // Run to cursor's, in line order, unless a breakpoint of the
            // user's is on its line already.
            let one_shot = (running.one_shot.as_ref())
                .filter(|one_shot| one_shot.path == path)
                .map(|one_shot| one_shot.line);
            let hidden = one_shot.filter(|line| !lines.contains(line)).map(|line| {
                let at = lines.partition_point(|sent| *sent < line);
                lines.insert(at, line);
                let breakpoint = SourceBreakpoint {
                    line: i64::from(line),
                    ..SourceBreakpoint::default()
                };
                breakpoints.insert(at, breakpoint);
                at
            });
            let generation = running.next_send;
            running.next_send += 1;
            let with_one_shot = one_shot.is_some();
            let change = running.changes.get(path).copied().unwrap_or(0);
            let send = FileSend {
                generation,
                lines: lines.clone(),
                change,
            };
            running.sent.insert(path.to_owned(), send);
            let arguments = SetBreakpointsArguments {
                source: Source {
                    name: path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned()),
                    path: Some(source_path(path)),
                    ..Source::default()
                },
                breakpoints: Some(breakpoints),
                ..SetBreakpointsArguments::default()
            };
            let reply = running
                .session
                .request::<request::SetBreakpoints>(&arguments);
            Some((reply, lines, generation, change, hidden, with_one_shot))
        });
        let Some((reply, lines, generation, change, hidden, with_one_shot)) = pending else {
            return false;
        };
        let path = path.to_owned();
        cx.spawn(async move |workbench, cx| {
            let reply: Result<BreakpointsBody, _> = reply.await;
            workbench
                .update(cx, |workbench, cx| {
                    let body = match reply {
                        Ok(body) => body,
                        Err(error) => {
                            // The adapter keeps the file's last set it took:
                            // a hidden breakpoint this send was taking out
                            // may still be in it.
                            if let Some(debugger) = workbench.debugger(cx) {
                                debugger.update(cx, |debugger, _| {
                                    let Some(running) = debugger.current(id) else {
                                        return;
                                    };
                                    let last = running.sent.get(&path).map(|send| send.generation);
                                    if last == Some(generation) && !with_one_shot {
                                        running.unconfirmed.insert(path.clone());
                                    }
                                });
                            }
                            workbench.request_failed(id, &error, cx);
                            if let Some(then) = then {
                                then(workbench, false, cx);
                            }
                            return;
                        }
                    };
                    let Some(debugger) = workbench.debugger(cx) else {
                        return;
                    };
                    debugger.update(cx, |debugger, cx| {
                        let Some(running) = debugger.current(id) else {
                            return;
                        };
                        // A later send's reply has the last word.
                        let last = running.sent.get(&path).map(|send| send.generation);
                        if last != Some(generation) {
                            return;
                        }
                        // The adapter holds the set as wanted now: with
                        // run to cursor's breakpoint if it's still set, none
                        // taken out.
                        let wanted =
                            (running.one_shot.as_ref()).is_some_and(|shot| shot.path == path);
                        if wanted == with_one_shot {
                            running.unconfirmed.remove(&path);
                        }
                        let mut lines = lines;
                        let mut answered = body.breakpoints;
                        if let Some(at) = hidden.filter(|at| *at < answered.len()) {
                            lines.remove(at);
                            answered.remove(at);
                        }
                        running.verify(path.clone(), change, &lines, answered);
                        debugger.tell(id, DebuggerEvent::Breakpoints(path), cx);
                    });
                    if let Some(then) = then {
                        then(workbench, true, cx);
                    }
                })
                .ok();
        })
        .detach();
        true
    }
}

/// What follows a breakpoint send: given whether the adapter answered it.
type SentThen = Box<dyn FnOnce(&mut Workbench, bool, &mut Context<Workbench>)>;

/// Holds each stopped file's read until the test sends: a file still
/// loading when its stop ends.
#[cfg(test)]
pub(crate) struct StopOpenGate(pub(crate) async_channel::Receiver<()>);

#[cfg(test)]
impl Global for StopOpenGate {}

/// A start's configuration, resolved off the main thread.
struct Resolved {
    id: u64,
    name: String,
    /// The process it attaches to, if it's an attach.
    attach: Option<u32>,
    root: PathBuf,
    /// With the extension's spec its adapter is held to, if it's one.
    options: Result<(fe_dap::SessionOptions, Option<AdapterSpec>), String>,
    host: DebugHost,
    settings: DebugSettings,
}
