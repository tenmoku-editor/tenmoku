//! The Claude Agent session host (the agents record's §§ 3, 4, 7 and 9,
//! card AG11): one adapter per window and root, a worktree lane per chat,
//! and the adapter's permission requests decided by the [`Policy`].
//!
//! - **One adapter per window and root.** Each workbench has one
//!   [`AcpHost`] ([`AcpHost::of`]), which spawns the adapter at its first
//!   chat in a trusted folder and keeps it while the root stays. The
//!   programs are what fe-acp's preflight finds on the login `PATH`
//!   ([`agent_command::login_path`], `fe_lsp::LoginPath`), `~/.claude/local`,
//!   mise shims and Homebrew, or the `agents.claude_code` paths: the same
//!   result the chat chooser reads, so the two never disagree. fe-acp's
//!   launcher spawns it in its own process group, with
//!   `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` on every spawn and respawn,
//!   so Claude Code's Bash runs nothing in the background (record § 14 F10).
//! - **The lane per chat.** A chat's first send opens a worktree lane
//!   (`LaneKind::External { host: "acp" }`, agent [`CLAUDE_AGENT`]) and a
//!   session whose `cwd` is its worktree, which the lane then claims. Each
//!   prompt first brings the user's saved tree in (Update lane, when its
//!   preconditions hold), starts the lane's turn, and, once the
//!   `session/prompt` response is in, freezes the worktree as the turn's
//!   revision ([`Workbench::end_worktree_turn`]). The prompt's task ends
//!   only after that freeze. Closing a chat closes its session and ends its
//!   lane (left for review with hunks pending), after its turn's freeze.
//! - **Tasks the host owns.** A chat's opening and each turn run in the
//!   host's own tasks, which go on if the caller drops what it was given;
//!   calls to open a chat while it opens share one opening. After each
//!   wait a task checks that its chat is still wanted, on the same adapter
//!   and root: an opening no longer wanted closes its session and ends its
//!   lane, and a turn stopped before its prompt was sent never sends it.
//!   A session not loaded under the adapter and the settings as they are
//!   is loaded again by the turn itself, before its prompt, so Stop stops
//!   it there too; and what the agent asks once its chat is stopped or
//!   closed is answered `Cancelled` at once, before the cancel goes out.
//!   A disconnection told late is dropped if the adapter respawned or was
//!   shut down since, or the chat closed.
//!   No lane is touched once the window's root is another, whose lanes the
//!   store then holds.
//! - **The profile.** fe-acp's [`ClaudeAgent`] sends the whole security
//!   profile on every new, load and resume, and re-loads a session whose
//!   profile changed before its next prompt. The host hands it the agent
//!   settings as they change, from the moment the adapter connects, and
//!   again just before each session opens or loads.
//! - **Login.** The chats are told "Not logged in" when the adapter's
//!   `_auth/status_update` says so ([`ClaudeAgent::auth_state`]): as each
//!   update arrives ([`AcpClient::auth_updates`]), and as a chat opens or
//!   loads, for an update that came before.
//! - **Claude Code's settings files** ([`ClaudeAgent::watched`]) are
//!   watched while the adapter runs, by kiln's [`ConfigWatcher`], which
//!   follows each file's links and re-stats them every few seconds. Its
//!   files are set as sessions open, and those not watched before are
//!   checked at once, so a change since a session's own check is seen. A
//!   directory's entries are watched as files; one added or removed is
//!   seen at the watcher's reconcile. A change re-checks every session
//!   ([`ClaudeAgent::settings_changed`]): one that now widens the sandbox
//!   has its turn cancelled, its pending requests answered `Cancelled`,
//!   and refuses prompts until the check passes again
//!   ([`AcpHostEvent::State`]).
//! - **Permission requests** ([`triage`]): the hard rules first (a
//!   `SandboxNetworkAccess` request always prompts, is never decided by
//!   policy nor remembered, and is refused at once for a loopback host; a
//!   file write outside the worktree or on a deny-list path is refused),
//!   then the [`Policy`], with `[agents.permissions]` as they are now and
//!   the chat's "Allow for this chat" answers kept in it. `ask` becomes an
//!   [`AcpHostEvent::Ask`] for the chat panel to show, answered with
//!   [`AcpHost::answer`], where an allow is checked again against the
//!   policy and the hard rules as they are then. Tenmoku selects
//!   `allow_once` or `reject_once`, never `allow_always`. A path is
//!   checked where it resolves, by the chat's own walk
//!   ([`chat_context::resolve`]); one that can't be resolved is outside.
//! - **The audit.** Every decided request is a line of the folder's audit
//!   trail ([`agent_audit`]), its destination taken while the request was
//!   made: `Cancelled` when the answer couldn't be sent, and an "Allow for
//!   this chat" is remembered only once sent.
//! - **Trust changes.** A root changed or no longer trusted, or the window
//!   closing, shuts the adapter down: running turns are cancelled, pending
//!   requests answered `Cancelled`, the sessions closed and the process
//!   group killed after fe-acp's grace, and each chat's lane ends. An
//!   adapter still starting is shut down as soon as it connects. A crash
//!   ends the lanes too (Abandoned), a turn's after its freeze, and tells
//!   the chats with the adapter's last stderr lines; the next prompt
//!   respawns the adapter and `session/load`s the chat's session, which
//!   reopens its lane.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::{Future as _, poll_fn},
    path::{Component, Path, PathBuf},
    pin::pin,
    rc::Rc,
    sync::Arc,
    task::{Poll, Waker},
    time::Duration,
};

use fe_acp::{
    AcpClient, AgentState, AuthKind, ClaudeAgent, Incoming, Lane as AgentLane, PermissionRequest,
    claude::{CLAUDE_TOOLS, ToolClass},
    claude_settings::{Environment, could_be_loopback},
    launch::{AgentProcess, LaunchSpec, Launched},
    preflight::{self, PreflightEnv, Report},
    schema::{
        ContentBlock, PermissionOption, PermissionOptionKind, PromptResponse, SessionConfigId,
        SessionConfigOption, SessionConfigValueId, SessionId, SessionModeId, SessionModeState,
        StopReason, ToolCallUpdate, ToolKind,
    },
};
use fe_chat::{
    ChatId,
    permissions::{Class, Level, Policy, Request, Target, is_loopback_host},
};
use fe_chat_view::{OfferedOption, PermissionAnswer, PermissionChoices, PermissionPrompt};
use fe_config::agent_settings::{AgentSettings, ClaudeCodeSettings};
use fe_editor::lane::{LaneEvent, LaneId, LaneKind, LaneState};
use futures::{
    FutureExt as _, StreamExt as _,
    channel::{mpsc, oneshot},
    future::{BoxFuture, Shared},
};
use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, EntityId, EventEmitter, Global, Subscription,
    Task, WeakEntity,
};
use kiln::core::{
    path_util::normalize_lexical,
    watch::{ConfigWatcher, ExtraFiles},
};
use kiln_l10n::verbatim;
use serde_json::Value;

use crate::{
    Workbench,
    agent_audit::{self, Destination, Entry, Target as AuditTarget, Verdict},
    agent_command::{self, Decider},
    chat_panel::chat_context,
    chat_tool_loop::{agent_settings, decider, set_policy},
    lane_worktree::MadeError,
};

#[cfg(test)]
#[path = "acp_host_tests.rs"]
mod tests;

/// The agent Claude Agent's lanes, proposals and audit lines are of.
pub(crate) const CLAUDE_AGENT: &str = "acp.claude-agent";

/// The lane's name when the adapter gives no title (record § 10).
const CLAUDE_AGENT_NAME: &str = verbatim!("Claude Agent");

/// The tool Claude Code's live sandbox network requests name (record § 14
/// F7): its own request, never class `other`.
pub(crate) const SANDBOX_NETWORK_ACCESS: &str = verbatim!("SandboxNetworkAccess");

/// What the host tells the chat panel.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AcpHostEvent {
    /// A session update of `chat`'s.
    Update {
        chat: ChatId,
        event: Box<fe_acp::AcpEvent>,
    },
    /// `chat`'s agent asks about tool call `tool`: show `prompt` under its
    /// row, and answer with [`AcpHost::answer`].
    Ask {
        chat: ChatId,
        tool: String,
        prompt: PermissionPrompt,
    },
    /// The ask about `tool` closed unanswered: the turn was cancelled, the
    /// adapter went, or trust was withdrawn.
    AskClosed { chat: ChatId, tool: String },
    /// `chat` can't go on as it was: refused by a settings change, its
    /// adapter gone, or its folder's trust withdrawn (`None`).
    State {
        chat: ChatId,
        state: Option<AgentState>,
    },
    /// `chat`'s session opened or loaded with these configuration options
    /// and modes, which seed the header's picker (record § 4 "New").
    Config {
        chat: ChatId,
        options: Vec<SessionConfigOption>,
        modes: Option<SessionModeState>,
    },
}

/// Where a saved Claude Agent chat was: what [`AcpHost::resume_chat`]
/// loads again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Saved {
    pub(crate) session: SessionId,
    pub(crate) lane: LaneId,
    pub(crate) worktree: PathBuf,
}

/// A connection to an adapter: the client, what it sends, the future to
/// drive, and its process when it is one.
pub(crate) struct Connection {
    pub(crate) client: AcpClient,
    pub(crate) incoming: mpsc::UnboundedReceiver<Incoming>,
    pub(crate) connection: BoxFuture<'static, fe_acp::Result<()>>,
    pub(crate) process: Option<AgentProcess>,
}

/// Connects to an adapter for the root at the given path, under the given
/// settings. Runs off the main thread: finding the programs runs them.
pub(crate) type Connect =
    Arc<dyn Fn(&Path, &ClaudeCodeSettings) -> Result<Connection, AgentState> + Send + Sync>;

/// How adapters are reached, and where Claude Code's settings files are:
/// the real ones unless a test sets its own.
#[derive(Clone)]
pub(crate) struct AcpLauncher {
    pub(crate) connect: Connect,
    pub(crate) environment: Environment,
    /// The `git` fe-acp resolves the sandbox's denied directories with.
    pub(crate) git: PathBuf,
}

impl Global for AcpLauncher {}

impl AcpLauncher {
    /// The real adapter, on this machine's settings files.
    fn system() -> AcpLauncher {
        AcpLauncher {
            connect: Arc::new(launch_adapter),
            environment: Environment::system(),
            git: PathBuf::from("git"),
        }
    }

    fn of(cx: &App) -> AcpLauncher {
        cx.try_global::<AcpLauncher>()
            .cloned()
            .unwrap_or_else(AcpLauncher::system)
    }
}

/// The adapter preflight finds, launched in `root`.
fn launch_adapter(root: &Path, settings: &ClaudeCodeSettings) -> Result<Connection, AgentState> {
    let login_path = agent_command::login_path();
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let mut env = PreflightEnv::new(home, login_path.clone());
    env.configured_claude = settings.claude.clone();
    env.configured_adapter = settings.adapter.clone();
    env.mise_data_dir = std::env::var_os("MISE_DATA_DIR").map(PathBuf::from);
    env.homebrew_prefix = std::env::var_os("HOMEBREW_PREFIX").map(PathBuf::from);
    let found = preflight::check(&env, &preflight::SystemProbe);
    let adapter = match found.adapter {
        Report::Found { path, .. } => path,
        Report::Missing { .. } => return Err(AgentState::AdapterNotInstalled),
        Report::TooOld { version, .. } => {
            let (major, minor, patch) = version;
            return Err(AgentState::AdapterTooOld {
                version: Some(format!("{major}.{minor}.{patch}")),
            });
        }
    };
    let claude = match found.claude {
        Report::Found { path, .. } => path,
        Report::Missing { .. } => return Err(AgentState::ClaudeNotInstalled),
        Report::TooOld { path, .. } => path,
    };
    let mut spec = LaunchSpec::new(Some(adapter), Some(claude), root);
    spec.path = login_path;
    Ok(fe_acp::launch::launch(&spec)?.into())
}

impl From<Launched> for Connection {
    fn from(launched: Launched) -> Connection {
        Connection {
            client: launched.client,
            incoming: launched.incoming,
            connection: launched.connection,
            process: Some(launched.process),
        }
    }
}

/// Each workbench's host, by the workbench's entity.
#[derive(Default)]
struct AcpHosts(HashMap<EntityId, Entity<AcpHost>>);

impl Global for AcpHosts {}

/// A running adapter.
#[derive(Clone)]
struct Running {
    agent: ClaudeAgent,
    /// The lanes' name: the adapter's `agentInfo.title`.
    title: Arc<str>,
    /// The spawn it is: a chat whose session was opened under another
    /// loads it again.
    generation: u64,
    /// Its process, for the stderr a disconnection shows.
    process: Option<AgentProcess>,
}

type Starting = Shared<Task<Result<Running, AgentState>>>;

/// What a chat's opening gives its callers: the host's own task makes it,
/// and goes on whatever becomes of them.
type Opened = Shared<BoxFuture<'static, Result<SessionId, AgentState>>>;

enum Slot {
    Idle,
    /// Spawning and initializing; its agent once connected, so a shutdown
    /// meanwhile reaches it.
    Starting {
        starting: Starting,
        agent: Option<ClaudeAgent>,
    },
    Running {
        running: Running,
        /// The settings files watched, set as sessions open.
        watched: ExtraFiles,
        /// The incoming pump, the auth status pump and the settings watch:
        /// dropped with it.
        _tasks: [Task<()>; 3],
    },
}

/// A permission request waiting for the user.
struct Ask {
    tool: String,
    request: PermissionRequest,
    /// The policy's request, for "Allow for this chat".
    asked: Request,
    prompt: PermissionPrompt,
    /// Where its line goes, taken as it was made.
    destination: Option<Destination>,
}

/// A chat's turn, from its prompt until its revision is frozen. The host's
/// own task runs it, whatever becomes of the caller.
struct Turn {
    /// Stop, for the task: before the prompt is sent it never is; once it
    /// is, `session/cancel`.
    stop: mpsc::UnboundedSender<()>,
    stopped: bool,
    /// The adapter went during it: its lane ends once it's frozen.
    disconnected: bool,
}

/// A chat being opened: callers of [`AcpHost::start_chat`] meanwhile share
/// it.
struct Opening {
    serial: u64,
    opened: Opened,
}

/// One Claude Agent chat.
struct Chat {
    /// Which opening of the chat this is: the task of an earlier one finds
    /// another and leaves it alone.
    serial: u64,
    /// The root its lane is of: once the window's root is another, a lane
    /// id names another lane, and nothing touches it.
    root: PathBuf,
    lane: LaneId,
    worktree: PathBuf,
    session: SessionId,
    /// The spawn its session was opened or last loaded under.
    generation: u64,
    /// The agent settings its session was opened or last loaded with: under
    /// others, its next turn loads it again first, where Stop can stop it.
    /// `None` while a load of it is in flight, and after one failed: the
    /// profile the adapter runs it under is unknown then, so the next turn
    /// loads it again too (carried F5), never fe-acp inside the prompt.
    settings: Option<AgentSettings>,
    asks: Vec<Ask>,
    turn: Option<Turn>,
    /// Closed while its turn ran: the turn's end ends its lane and closes
    /// its session.
    closed: bool,
    /// Its session is being loaded again before a turn: the history the
    /// adapter replays is already shown, so it isn't passed on.
    reloading: bool,
    /// Dropped with it, settling `retired`.
    retiring: oneshot::Sender<()>,
    /// Settles once it's gone: an opening of the chat while it's closed,
    /// its turn still ending, waits for it, and then for its session's
    /// close (`AcpHost::closing`, registered as it goes).
    retired: Done,
}

/// A turn's chat as its task finds it.
struct TurnAt {
    /// Its session is open in the adapter the turn runs on, under the
    /// settings as they are.
    loaded: bool,
    /// Its session was opened under another spawn: loading it reopens the
    /// lane.
    respawned: bool,
    root: PathBuf,
    lane: LaneId,
    worktree: PathBuf,
    session: SessionId,
}

/// A future that settles once something is over.
type Done = Shared<BoxFuture<'static, ()>>;

/// What settles a [`Done`] when it's dropped, and the [`Done`].
fn done() -> (oneshot::Sender<()>, Done) {
    let (over, done) = oneshot::channel::<()>();
    (over, done.map(|_| ()).boxed().shared())
}

/// A saved session being loaded for a chat's opening `serial`.
struct Loading {
    chat: ChatId,
    serial: u64,
    /// Settles once that load ended, its session closed if it was undone:
    /// a later load of the session waits for it.
    done: Done,
}

/// What a spawn sent, shared by its pump and [`AcpHost::deliver`].
type Inbox = Rc<RefCell<mpsc::UnboundedReceiver<Incoming>>>;

/// Whether the pump is held ([`AcpHost::hold_pump`]), and its waker then.
#[derive(Default)]
struct PumpHold {
    held: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

/// One window's Claude Agent: its adapter, for its root, and its chats.
pub(crate) struct AcpHost {
    workbench: WeakEntity<Workbench>,
    /// The root the adapter was spawned for.
    root: Option<PathBuf>,
    slot: Slot,
    generation: u64,
    chats: HashMap<ChatId, Chat>,
    opening: HashMap<ChatId, Opening>,
    /// The last chat opening's number.
    serial: u64,
    /// The chats being resumed, by their saved session: what the adapter
    /// replays as it loads one is passed on, as the chat's transcript.
    resuming: HashMap<SessionId, Loading>,
    /// The sessions being closed, until `session/close` is answered, with
    /// the number of their close: a load of one waits for it.
    closing: HashMap<SessionId, (u64, Done)>,
    /// The last close's number.
    closes: u64,
    /// What the adapter of a spawn sent and nothing handled yet: the pump
    /// takes from it, and [`AcpHost::deliver`] drains it before a load's or
    /// a prompt's end is told, so every update before it is handled first.
    inbox: Option<(u64, Inbox)>,
    /// Holds the pump, for tests of that order.
    pump_hold: Rc<PumpHold>,
    /// The running adapter's login state, as last told to the chats.
    auth: Option<AgentState>,
    /// Class levels as the settings are at each request, and the chats'
    /// "Allow for this chat" answers.
    policy: Policy,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AcpHostEvent> for AcpHost {}

impl AcpHost {
    /// Whether any workbench has a host made.
    #[cfg(test)]
    pub(crate) fn any_made(cx: &App) -> bool {
        cx.try_global::<AcpHosts>()
            .is_some_and(|hosts| !hosts.0.is_empty())
    }

    /// `workbench`'s host, made the first time.
    pub(crate) fn of(workbench: &Entity<Workbench>, cx: &mut App) -> Entity<AcpHost> {
        let id = workbench.entity_id();
        if let Some(host) = cx
            .try_global::<AcpHosts>()
            .and_then(|hosts| hosts.0.get(&id))
        {
            return host.clone();
        }
        let host = cx.new(|cx| AcpHost::new(workbench, cx));
        cx.default_global::<AcpHosts>().0.insert(id, host.clone());
        host
    }

    fn new(workbench: &Entity<Workbench>, cx: &mut Context<AcpHost>) -> AcpHost {
        let id = workbench.entity_id();
        let subscriptions = vec![
            cx.observe(workbench, |host, _, cx| host.folder_changed(cx)),
            kiln_shell::trust::observe(cx, |host, cx| host.folder_changed(cx)),
            cx.observe_global::<kiln::GlobalSettings<fe_config::Settings>>(|host, cx| {
                host.settings_changed(cx)
            }),
            cx.observe_release(workbench, move |host, _, cx| {
                host.shut_down(None, cx);
                if let Some(hosts) = cx.try_global::<AcpHosts>()
                    && hosts.0.contains_key(&id)
                {
                    cx.global_mut::<AcpHosts>().0.remove(&id);
                }
            }),
        ];
        AcpHost {
            workbench: workbench.downgrade(),
            root: None,
            slot: Slot::Idle,
            generation: 0,
            chats: HashMap::new(),
            opening: HashMap::new(),
            serial: 0,
            resuming: HashMap::new(),
            closing: HashMap::new(),
            closes: 0,
            inbox: None,
            pump_hold: Rc::default(),
            auth: None,
            policy: Policy::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The workbench's root, if it has one and it's trusted.
    fn trusted_root(&self, cx: &App) -> Option<PathBuf> {
        let workbench = self.workbench.upgrade()?;
        let workbench = workbench.read(cx);
        workbench
            .root()
            .filter(|_| workbench.root_trusted())
            .map(Path::to_owned)
    }

    /// Whether `chat` is a Claude Agent chat of this window's, open.
    pub(crate) fn has_chat(&self, chat: ChatId) -> bool {
        self.chats.get(&chat).is_some_and(|chat| !chat.closed)
    }

    /// `chat`'s lane, once it has one.
    pub(crate) fn lane(&self, chat: ChatId) -> Option<LaneId> {
        self.chats.get(&chat).map(|chat| chat.lane)
    }

    /// `chat`'s lane's worktree, once it has one.
    pub(crate) fn worktree(&self, chat: ChatId) -> Option<PathBuf> {
        self.chats.get(&chat).map(|chat| chat.worktree.clone())
    }

    /// `chat`'s session, once it has one.
    pub(crate) fn session(&self, chat: ChatId) -> Option<SessionId> {
        self.chats.get(&chat).map(|chat| chat.session.clone())
    }

    /// The tool calls of `chat`'s asks waiting for the user.
    pub(crate) fn asking(&self, chat: ChatId) -> Vec<String> {
        (self.chats.get(&chat).into_iter())
            .flat_map(|chat| chat.asks.iter().map(|ask| ask.tool.clone()))
            .collect()
    }

    /// Whether `chat` has a turn running, from its prompt until its
    /// revision is frozen.
    pub(crate) fn turn_running(&self, chat: ChatId) -> bool {
        self.chats
            .get(&chat)
            .is_some_and(|chat| chat.turn.is_some())
    }

    /// The running adapter's spawn, if one runs.
    fn running_generation(&self) -> Option<u64> {
        match &self.slot {
            Slot::Running { running, .. } => Some(running.generation),
            Slot::Idle | Slot::Starting { .. } => None,
        }
    }

    /// The adapter, spawned and initialized if it isn't: for the trusted
    /// root, or refused.
    fn adapter(&mut self, cx: &mut Context<AcpHost>) -> Starting {
        let refused = |state: AgentState| Task::ready(Err(state)).shared();
        let Some(root) = self.trusted_root(cx) else {
            return refused(untrusted());
        };
        if self.root.as_ref().is_some_and(|old| *old != root) {
            self.shut_down(None, cx);
        }
        // Only in a git repository, checked before anything is spawned.
        if !in_git_repository(&root) {
            return refused(AgentState::NotAGitRepository);
        }
        match &self.slot {
            Slot::Starting { starting, .. } => return starting.clone(),
            Slot::Running { running, .. } => return Task::ready(Ok(running.clone())).shared(),
            Slot::Idle => {}
        }
        self.generation += 1;
        let generation = self.generation;
        self.root = Some(root.clone());
        let launcher = AcpLauncher::of(cx);
        let claude_code = agent_settings(cx).claude_code;
        let connect = launcher.connect.clone();
        let connecting = cx.background_spawn(async move { connect(&root, &claude_code) });
        let starting = cx
            .spawn(async move |this, cx| {
                let result = match connecting.await {
                    Ok(connection) => {
                        let started = this.update(cx, |host, cx| {
                            host.connected(generation, connection, &launcher, cx)
                        });
                        match started {
                            Ok(initializing) => initializing.await,
                            Err(_) => Err(gone()),
                        }
                    }
                    Err(state) => Err(state),
                };
                this.update(cx, |host, cx| host.started(generation, result.clone(), cx))
                    .ok();
                result
            })
            .shared();
        self.slot = Slot::Starting {
            starting: starting.clone(),
            agent: None,
        };
        starting
    }

    /// Spawn `generation` connected: drives its connection, pumps what it
    /// sends to the chats, and initializes it. One shut down or replaced
    /// while it spawned is shut down at once.
    fn connected(
        &mut self,
        generation: u64,
        connection: Connection,
        launcher: &AcpLauncher,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<Running, AgentState>> {
        let Connection {
            client,
            incoming,
            connection,
            process,
        } = connection;
        // The settings as they are now: they may have changed while it
        // spawned.
        let agent = ClaudeAgent::new(
            client,
            process.clone(),
            launcher.environment.clone(),
            launcher.git.clone(),
            agent_settings(cx),
        );
        // Driven to its end whatever becomes of the host: shutdown's
        // `session/close` goes through it.
        let driven = cx.background_spawn(connection);
        cx.spawn(async move |this, cx| {
            let ended = driven.await;
            if let Err(error) = &ended {
                log::info!("Claude Agent's connection ended: {error}");
            }
            this.update(cx, |host, cx| host.ended(generation, cx)).ok();
        })
        .detach();
        if generation != self.generation {
            detach_shutdown(agent, Vec::new(), cx);
            return Task::ready(Err(gone()));
        }
        if let Slot::Starting {
            agent: connected, ..
        } = &mut self.slot
        {
            *connected = Some(agent.clone());
        }
        let pump = self.pump(generation, incoming, cx);
        // Watched before initialize, so no update is missed.
        let auth = self.auth_pump(generation, agent.client().auth_updates(), cx);
        cx.spawn(async move |this, cx| {
            let response = agent.initialize().await?;
            let title = (response.agent_info.and_then(|info| info.title))
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| CLAUDE_AGENT_NAME.to_owned());
            let running = Running {
                agent,
                title: title.into(),
                generation,
                process,
            };
            this.update(cx, |host, cx| {
                // Shut down meanwhile, its agent with it.
                if host.generation != generation {
                    return Err(gone());
                }
                let (watch, watched) = host.watch(running.clone(), cx)?;
                host.slot = Slot::Running {
                    running: running.clone(),
                    watched,
                    _tasks: [pump, auth, watch],
                };
                Ok(running)
            })
            .map_err(|_| gone())?
        })
    }

    /// The spawn `generation` is ready, or failed.
    fn started(
        &mut self,
        generation: u64,
        result: Result<Running, AgentState>,
        cx: &mut Context<AcpHost>,
    ) {
        if generation != self.generation {
            // Shut down meanwhile: this spawn is no one's.
            if let Ok(running) = result {
                detach_shutdown(running.agent, Vec::new(), cx);
            }
            return;
        }
        if let Err(state) = result {
            log::info!("Claude Agent didn't start: {state:?}");
            if let Slot::Starting {
                agent: Some(agent), ..
            } = std::mem::replace(&mut self.slot, Slot::Idle)
            {
                detach_shutdown(agent, Vec::new(), cx);
            }
        }
    }

    /// Hands what spawn `generation` sends to its chats, in order.
    fn pump(
        &mut self,
        generation: u64,
        incoming: mpsc::UnboundedReceiver<Incoming>,
        cx: &mut Context<AcpHost>,
    ) -> Task<()> {
        let inbox: Inbox = Rc::new(RefCell::new(incoming));
        self.inbox = Some((generation, inbox.clone()));
        let hold = self.pump_hold.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let next = poll_fn(|task| {
                    if hold.held.get() {
                        *hold.waker.borrow_mut() = Some(task.waker().clone());
                        return Poll::Pending;
                    }
                    inbox.borrow_mut().poll_next_unpin(task)
                });
                let Some(message) = next.await else {
                    return;
                };
                let handled = this.update(cx, |host, cx| {
                    if host.generation == generation {
                        host.incoming(message, cx);
                    }
                });
                if handled.is_err() {
                    return;
                }
            }
        })
    }

    /// Handles at once everything the running spawn sent that the pump
    /// hasn't: the barrier before a load's or a prompt's end is told (the
    /// adapter sends a turn's or a replay's updates before its response, and
    /// fe-acp queues them before the response's future ends).
    fn deliver(&mut self, cx: &mut Context<AcpHost>) {
        let Some((generation, inbox)) = self.inbox.clone() else {
            return;
        };
        if generation != self.generation {
            return;
        }
        loop {
            let next = inbox.borrow_mut().try_recv();
            match next {
                Ok(message) => self.incoming(message, cx),
                Err(_) => return,
            }
        }
    }

    /// As if the running spawn's connection just ended.
    #[cfg(test)]
    pub(crate) fn end_connection(&mut self, cx: &mut Context<AcpHost>) {
        self.ended(self.generation, cx);
    }

    /// Holds the pump, or lets it go on: [`AcpHost::deliver`] still drains.
    #[cfg(test)]
    pub(crate) fn hold_pump(&self, held: bool) {
        self.pump_hold.held.set(held);
        if !held && let Some(waker) = self.pump_hold.waker.borrow_mut().take() {
            waker.wake();
        }
    }

    /// Tells the chats of spawn `generation` of its auth status changes.
    fn auth_pump(
        &self,
        generation: u64,
        mut updates: mpsc::UnboundedReceiver<AuthKind>,
        cx: &mut Context<AcpHost>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while updates.next().await.is_some() {
                let handled = this.update(cx, |host, cx| {
                    if host.generation == generation {
                        host.check_auth(cx);
                    }
                });
                if handled.is_err() {
                    return;
                }
            }
        })
    }

    /// Watches Claude Code's settings files for `running`'s sessions while
    /// it runs (see the module docs): its files are set as sessions open
    /// ([`AcpHost::rewatch`]).
    fn watch(
        &self,
        running: Running,
        cx: &mut Context<AcpHost>,
    ) -> Result<(Task<()>, ExtraFiles), AgentState> {
        let (changed, mut changes) = mpsc::unbounded();
        let watcher = ConfigWatcher::new(Vec::new(), move |_| {
            changed.unbounded_send(()).ok();
        })
        .map_err(|error| AgentState::Failed {
            details: error.to_string(),
        })?;
        let watched = watcher.extra_files();
        let task = cx.spawn(async move |this, cx| {
            // Stops with the task.
            let _watcher = watcher;
            while changes.next().await.is_some() {
                while changes.try_recv().is_ok() {}
                let refused = running.agent.settings_changed().await;
                let landed = this.update(cx, |host, cx| {
                    if host.generation == running.generation {
                        host.refused(refused, cx);
                        // A drop-in added or removed: watch it as it is.
                        host.rewatch();
                    }
                });
                if landed.is_err() {
                    return;
                }
            }
        });
        Ok((task, watched))
    }

    /// Watches the settings files the adapter's sessions read now. The
    /// files not watched before are reported at once, so a change made
    /// since a session's check is seen.
    fn rewatch(&self) {
        if let Slot::Running {
            running, watched, ..
        } = &self.slot
        {
            watched.set(watch_files(&running.agent.watched()));
        }
    }

    /// The settings check now refuses these sessions: their turns were
    /// cancelled, and their asks answered `Cancelled`.
    fn refused(&mut self, refused: Vec<(SessionId, AgentState)>, cx: &mut Context<AcpHost>) {
        for (session, state) in refused {
            let Some(id) = self.chat_of(&session) else {
                continue;
            };
            self.close_asks(id, Decider::Hard, cx);
            cx.emit(AcpHostEvent::State {
                chat: id,
                state: Some(state),
            });
        }
    }

    /// Tells the open chats "Not logged in" when the adapter's latest
    /// `_auth/status_update` says so and they weren't told already.
    fn check_auth(&mut self, cx: &mut Context<AcpHost>) {
        let Slot::Running { running, .. } = &self.slot else {
            return;
        };
        let now = running.agent.auth_state();
        if now.is_some() && now != self.auth {
            let open: Vec<ChatId> = (self.chats.iter())
                .filter(|(_, chat)| !chat.closed)
                .map(|(id, _)| *id)
                .collect();
            for chat in open {
                cx.emit(AcpHostEvent::State {
                    chat,
                    state: now.clone(),
                });
            }
        }
        self.auth = now;
    }

    /// Whether `chat` was stopped or closed: what its agent asks now is
    /// answered `Cancelled`, before the cancel reaches the adapter.
    fn stopping(&self, chat: ChatId) -> bool {
        self.chats
            .get(&chat)
            .is_some_and(|chat| chat.closed || chat.turn.as_ref().is_some_and(|turn| turn.stopped))
    }

    /// Retry for open chat `chat`: the adapter, spawned again if it went,
    /// and Claude Code's settings checked again for every session it has
    /// open. `Err` with the state that still refuses `chat`; the other
    /// sessions refused are told as a change would tell them. A session the
    /// spawn doesn't have yet is checked as its next turn loads it.
    pub(crate) fn recheck(
        &mut self,
        chat: ChatId,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<(), AgentState>> {
        let Some(session) = (self.chats.get(&chat))
            .filter(|open| !open.closed)
            .map(|open| open.session.clone())
        else {
            return Task::ready(Err(not_a_chat(chat)));
        };
        let adapter = self.adapter(cx);
        cx.spawn(async move |this, cx| {
            let running = adapter.await?;
            let refused = running.agent.settings_changed().await;
            let still = (refused.iter())
                .find(|(of, _)| *of == session)
                .map(|(_, state)| state.clone());
            this.update(cx, |host, cx| {
                if host.running_generation() == Some(running.generation) {
                    host.refused(refused, cx);
                }
            })
            .map_err(|_| gone())?;
            still.map_or(Ok(()), Err)
        })
    }

    /// The chat whose session is `session`.
    fn chat_of(&self, session: &SessionId) -> Option<ChatId> {
        (self.chats.iter())
            .find(|(_, chat)| chat.session == *session)
            .map(|(id, _)| *id)
    }

    fn incoming(&mut self, message: Incoming, cx: &mut Context<AcpHost>) {
        match message {
            Incoming::Update { session_id, event } => {
                // A load's replay only while that load is its chat's opening:
                // not one whose chat was closed, and opened again since.
                let chat = (self.chat_of(&session_id)).or_else(|| {
                    let loading = self.resuming.get(&session_id)?;
                    (self.opening.get(&loading.chat))
                        .is_some_and(|opening| opening.serial == loading.serial)
                        .then_some(loading.chat)
                });
                let Some(chat) = chat else {
                    return;
                };
                let history = !matches!(
                    event,
                    fe_acp::AcpEvent::TitleChanged(_)
                        | fe_acp::AcpEvent::ConfigOptions(_)
                        | fe_acp::AcpEvent::ModeChanged(_)
                        | fe_acp::AcpEvent::Ignored(_)
                );
                if history && self.chats.get(&chat).is_some_and(|open| open.reloading) {
                    log::debug!("Claude Agent: {chat}'s replay isn't shown again");
                    return;
                }
                cx.emit(AcpHostEvent::Update {
                    chat,
                    event: Box::new(event),
                });
            }
            Incoming::Permission(request) => self.permission(request, cx),
        }
    }

    /// Decides a permission request by the hard rules and the policy, or
    /// asks the user (see [`triage`]).
    fn permission(&mut self, request: PermissionRequest, cx: &mut Context<AcpHost>) {
        set_policy(
            &mut self.policy,
            &agent_settings(cx).effective_permissions(),
        );
        let destination = self
            .root
            .as_deref()
            .and_then(|root| agent_audit::destination(root, cx));
        // A session no chat holds is answered `Cancelled`, its class and
        // target as the root would show them.
        let Some(id) = self.chat_of(request.session_id()) else {
            let root = self.root.clone().unwrap_or_default();
            let triaged = triage(
                request.tool_call(),
                request.options(),
                ChatId::new(),
                &root,
                &self.policy,
            );
            let cancelled = triaged.cancelled(Decider::Hard);
            log::warn!("Claude Agent: a permission request for an unknown session; cancelled");
            settle(request, cancelled, destination.as_ref(), cx);
            return;
        };
        let worktree = self.chats[&id].worktree.clone();
        let triaged = triage(
            request.tool_call(),
            request.options(),
            id,
            &worktree,
            &self.policy,
        );
        // Cancelled already, as its turn's cancel reached it in the queue,
        // or its chat stopped or closed: answered `Cancelled`.
        if !request.is_pending() || self.stopping(id) {
            settle(
                request,
                triaged.cancelled(Decider::User),
                destination.as_ref(),
                cx,
            );
            return;
        }
        match triaged {
            Triage::Answer(answer) => {
                settle(request, answer, destination.as_ref(), cx);
            }
            Triage::Ask { asked, prompt } => {
                let tool = request.tool_call().tool_call_id.0.to_string();
                cx.emit(AcpHostEvent::Ask {
                    chat: id,
                    tool: tool.clone(),
                    prompt: prompt.clone(),
                });
                if let Some(chat) = self.chats.get_mut(&id) {
                    chat.asks.push(Ask {
                        tool,
                        request,
                        asked,
                        prompt,
                        destination,
                    });
                }
            }
        }
    }

    /// The user answered `chat`'s ask about `tool`. An allow is checked
    /// again against the policy and the hard rules as they are now, which
    /// may refuse it; and it's remembered for the chat, or audited as
    /// allowed, only once it was sent.
    pub(crate) fn answer(
        &mut self,
        chat: ChatId,
        tool: &str,
        answer: PermissionAnswer,
        cx: &mut Context<AcpHost>,
    ) {
        let Some(open) = self.chats.get_mut(&chat) else {
            return;
        };
        let Some(at) = open.asks.iter().position(|ask| ask.tool == tool) else {
            return;
        };
        let ask = open.asks.remove(at);
        let worktree = open.worktree.clone();
        let answer = if self.stopping(chat) {
            PermissionAnswer::Stopped
        } else {
            answer
        };
        if !ask.prompt.offers(&answer) && answer != PermissionAnswer::Stopped {
            log::warn!("Claude Agent: {answer:?} isn't offered for {tool}; cancelling it");
            let cancelled = answered(
                &ask.asked,
                &PermissionAnswer::Stopped,
                ask.request.options(),
            );
            settle(ask.request, cancelled, ask.destination.as_ref(), cx);
            return;
        }
        let mut answered = answered(&ask.asked, &answer, ask.request.options());
        if answered.verdict == Verdict::Allow {
            set_policy(
                &mut self.policy,
                &agent_settings(cx).effective_permissions(),
            );
            let now = triage(
                ask.request.tool_call(),
                ask.request.options(),
                chat,
                &worktree,
                &self.policy,
            );
            if let Triage::Answer(refusal) = now
                && refusal.verdict == Verdict::Deny
            {
                answered = refusal;
            }
        }
        let remember = answered.verdict == Verdict::Allow && remembers(&ask.asked, &answer);
        let answered = settle(ask.request, answered, ask.destination.as_ref(), cx);
        if remember && answered.verdict == Verdict::Allow {
            self.policy.remember(&ask.asked);
        }
    }

    /// Answers `chat`'s asks `Cancelled`, each a line of the audit: by the
    /// user (Stop) or by `by`.
    fn close_asks(&mut self, id: ChatId, by: Decider, cx: &mut Context<AcpHost>) {
        let Some(chat) = self.chats.get_mut(&id) else {
            return;
        };
        let session = chat.session.clone();
        for ask in std::mem::take(&mut chat.asks) {
            let audit = Answered {
                choice: Choice::Cancel,
                verdict: Verdict::Cancelled,
                by: by.clone(),
                class: ask.asked.class,
                target: ask.prompt.target.clone(),
            }
            .entry(&session);
            if let Some(destination) = ask.destination {
                destination.record(&audit, cx);
            }
            cx.emit(AcpHostEvent::AskClosed {
                chat: id,
                tool: ask.tool,
            });
            // Dropped: answered `Cancelled`, if a cancel didn't already.
            drop(ask.request);
        }
    }

    /// Opens Claude Agent chat `chat`: its worktree lane, then its session
    /// in that worktree. The task gives the session's id. The host's own
    /// task opens it, shared by every call meanwhile: one lane and one
    /// session per chat, whatever becomes of the callers.
    pub(crate) fn start_chat(
        &mut self,
        chat: ChatId,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<SessionId, AgentState>> {
        self.open(chat, None, cx)
    }

    /// Resumes saved Claude Agent chat `chat` (record § 5 "Persistence and
    /// resume"): its session loaded again with `session/load` in its lane's
    /// worktree, with the whole current profile, what the adapter replays
    /// meanwhile passed on as the chat's updates. Refused as `Failed` when
    /// the lane is no longer the chat's (cleared, or its worktree gone) or
    /// the adapter can't load the session. Shared as an opening is.
    pub(crate) fn resume_chat(
        &mut self,
        chat: ChatId,
        saved: Saved,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<SessionId, AgentState>> {
        self.open(chat, Some(saved), cx)
    }

    /// Opens `chat`, new or `saved`, in the host's own task.
    fn open(
        &mut self,
        chat: ChatId,
        saved: Option<Saved>,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<SessionId, AgentState>> {
        if let Some(open) = self.chats.get(&chat) {
            if !open.closed {
                return Task::ready(Ok(open.session.clone()));
            }
            // Closed, its turn still ending: opened again once it's gone.
            let retired = open.retired.clone();
            return cx.spawn(async move |this, cx| {
                retired.await;
                let again = this
                    .update(cx, |host, cx| host.open(chat, saved, cx))
                    .map_err(|_| gone())?;
                again.await
            });
        }
        if let Some(opening) = self.opening.get(&chat) {
            return cx.background_spawn(opening.opened.clone());
        }
        self.serial += 1;
        let serial = self.serial;
        let adapter = self.adapter(cx);
        let (done, opened) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = match saved {
                None => AcpHost::open_chat(&this, chat, serial, adapter, cx).await,
                Some(saved) => AcpHost::reload_chat(&this, chat, serial, adapter, saved, cx).await,
            };
            this.update(cx, |host, _| {
                if (host.opening.get(&chat)).is_some_and(|opening| opening.serial == serial) {
                    host.opening.remove(&chat);
                }
            })
            .ok();
            done.send(result).ok();
        })
        .detach();
        let opened = (opened.map(|result| result.unwrap_or_else(|_| Err(gone()))))
            .boxed()
            .shared();
        let opening = Opening {
            serial,
            opened: opened.clone(),
        };
        self.opening.insert(chat, opening);
        cx.background_spawn(opened)
    }

    /// [`AcpHost::start_chat`]'s task. After each wait it checks that the
    /// opening is still wanted, on the same adapter and root; if not, what
    /// it made is undone: the session closed, the lane ended.
    async fn open_chat(
        this: &WeakEntity<AcpHost>,
        chat: ChatId,
        serial: u64,
        adapter: Starting,
        cx: &mut AsyncApp,
    ) -> Result<SessionId, AgentState> {
        let running = adapter.await?;
        let generation = running.generation;
        let wanted = move |host: &AcpHost| {
            (host.opening.get(&chat)).is_some_and(|opening| opening.serial == serial)
                && host.running_generation() == Some(generation)
        };
        let (root, workbench) = this
            .read_with(cx, |host, _| {
                (
                    host.root.clone().filter(|_| wanted(host)),
                    host.workbench.clone(),
                )
            })
            .map_err(|_| gone())?;
        let root = root.ok_or_else(gone)?;
        let opened = workbench
            .update(cx, |workbench, cx| {
                if !lanes_of(workbench, &root) {
                    return Err(gone());
                }
                let opened = workbench.open_worktree_lane(
                    running.title.clone(),
                    CLAUDE_AGENT.into(),
                    None,
                    LaneKind::External { host: "acp".into() },
                    cx,
                );
                opened.map_err(|refused| AgentState::Failed {
                    details: refused.message(cx),
                })
            })
            .map_err(|_| gone())?;
        let (lane, made) = opened?;
        let worktree = match made.await {
            Ok(worktree) => worktree,
            Err(MadeError::Git(error)) => {
                return Err(AgentState::Failed {
                    details: error.to_string(),
                });
            }
            Err(_) => return Err(gone()),
        };
        let undo = |session: Option<SessionId>, cx: &mut AsyncApp| {
            if let Some(session) = session {
                cx.update(|cx| close_session(&running.agent, session, cx));
                this.update(cx, |host, _| host.rewatch()).ok();
            }
            cx.update(|cx| end_lane(&workbench, &root, lane, cx));
        };
        // The profile as the settings are now.
        let settings = this.update(cx, |host, cx| {
            wanted(host).then(|| {
                let settings = agent_settings(cx);
                running.agent.set_settings(settings.clone());
                settings
            })
        });
        let Ok(Some(settings)) = settings else {
            undo(None, cx);
            return Err(gone());
        };
        let opened = running
            .agent
            .new_session(&AgentLane {
                root: root.clone(),
                worktree: worktree.clone(),
            })
            .await;
        let (session, options, modes) = match opened {
            Ok(response) => (
                response.session_id,
                response.config_options.unwrap_or_default(),
                response.modes,
            ),
            Err(state) => {
                undo(None, cx);
                return Err(state);
            }
        };
        if !this.read_with(cx, |host, _| wanted(host)).unwrap_or(false) {
            undo(Some(session), cx);
            return Err(gone());
        }
        // No wait from here on: nothing changes in between.
        let claimed = workbench.update(cx, |workbench, cx| {
            workbench.lanes.update(cx, |store, cx| {
                store.claim(lane, session.0.clone());
                cx.notify();
            })
        });
        if claimed.is_err() {
            undo(Some(session), cx);
            return Err(gone());
        }
        let (retiring, retired) = done();
        this.update(cx, |host, cx| {
            host.chats.insert(
                chat,
                Chat {
                    serial,
                    root,
                    lane,
                    worktree,
                    session: session.clone(),
                    generation,
                    settings: Some(settings),
                    asks: Vec::new(),
                    turn: None,
                    closed: false,
                    reloading: false,
                    retiring,
                    retired,
                },
            );
            host.rewatch();
            cx.emit(AcpHostEvent::Config {
                chat,
                options,
                modes,
            });
            // Told as the others are, or alone if they were told already.
            match (&host.auth, running.agent.auth_state()) {
                (Some(told), Some(now)) if *told == now => cx.emit(AcpHostEvent::State {
                    chat,
                    state: Some(now),
                }),
                _ => host.check_auth(cx),
            }
        })
        .map_err(|_| gone())?;
        Ok(session)
    }

    /// [`AcpHost::resume_chat`]'s task. After each wait it checks that the
    /// opening is still wanted, on the same adapter and root; if not, the
    /// session loaded is closed. The lane is left as it was: its next turn
    /// reopens it.
    async fn reload_chat(
        this: &WeakEntity<AcpHost>,
        chat: ChatId,
        serial: u64,
        adapter: Starting,
        saved: Saved,
        cx: &mut AsyncApp,
    ) -> Result<SessionId, AgentState> {
        let running = adapter.await?;
        let generation = running.generation;
        let wanted = move |host: &AcpHost| {
            (host.opening.get(&chat)).is_some_and(|opening| opening.serial == serial)
                && host.running_generation() == Some(generation)
        };
        let (root, workbench) = this
            .read_with(cx, |host, _| {
                (
                    host.root.clone().filter(|_| wanted(host)),
                    host.workbench.clone(),
                )
            })
            .map_err(|_| gone())?;
        let root = root.ok_or_else(gone)?;
        let kept = workbench
            .update(cx, |workbench, cx| {
                lanes_of(workbench, &root) && lane_kept(workbench, &saved, cx)
            })
            .map_err(|_| gone())?;
        if !kept {
            return Err(unresumable(saved.lane));
        }
        let session = saved.session.clone();
        // An earlier load of the session, for an opening of the chat closed
        // since, ends first, and a close of it is answered first: its replay
        // and its close never meet this load.
        loop {
            let earlier = this
                .read_with(cx, |host, _| {
                    (host.resuming.get(&session))
                        .filter(|loading| loading.serial != serial)
                        .map(|loading| loading.done.clone())
                        .or_else(|| host.closing.get(&session).map(|(_, closed)| closed.clone()))
                })
                .map_err(|_| gone())?;
            match earlier {
                Some(earlier) => earlier.await,
                None => break,
            }
        }
        // Held until this load is over, its undo done.
        let (_loading, loaded_done) = done();
        let settings = this.update(cx, |host, cx| {
            wanted(host).then(|| {
                let settings = agent_settings(cx);
                running.agent.set_settings(settings.clone());
                let loading = Loading {
                    chat,
                    serial,
                    done: loaded_done,
                };
                host.resuming.insert(session.clone(), loading);
                settings
            })
        });
        let Ok(Some(settings)) = settings else {
            return Err(gone());
        };
        let dirs = AgentLane {
            root: root.clone(),
            worktree: saved.worktree.clone(),
        };
        let loaded = running.agent.load_session(session.clone(), &dirs).await;
        // Undone, the session's close is registered before the load's entry
        // goes: a load of it from then on waits for the close's answer.
        let (still, closed) = this
            .update(cx, |host, cx| {
                // The replay, all of it, before the load's end.
                host.deliver(cx);
                let still = wanted(host);
                let closed = (!still && loaded.is_ok())
                    .then(|| host.close_session(generation, session.clone(), cx))
                    .flatten();
                if (host.resuming.get(&session)).is_some_and(|loading| loading.serial == serial) {
                    host.resuming.remove(&session);
                }
                (still, closed)
            })
            .unwrap_or((false, None));
        if let Some(closed) = closed {
            closed.await;
        }
        let loaded = loaded?;
        if !still {
            return Err(gone());
        }
        // No wait from here on.
        let claimed = workbench.update(cx, |workbench, cx| {
            lanes_of(workbench, &root)
                && workbench.lanes.update(cx, |store, cx| {
                    let claimed = store.claim(saved.lane, session.0.clone());
                    cx.notify();
                    claimed
                })
        });
        if !matches!(claimed, Ok(true)) {
            let closed = this
                .update(cx, |host, cx| {
                    host.close_session(generation, session.clone(), cx)
                })
                .ok()
                .flatten();
            if let Some(closed) = closed {
                closed.await;
            }
            return Err(unresumable(saved.lane));
        }
        let (retiring, retired) = done();
        this.update(cx, |host, cx| {
            host.chats.insert(
                chat,
                Chat {
                    serial,
                    root,
                    lane: saved.lane,
                    worktree: saved.worktree,
                    session: session.clone(),
                    generation,
                    settings: Some(settings),
                    asks: Vec::new(),
                    turn: None,
                    closed: false,
                    reloading: false,
                    retiring,
                    retired,
                },
            );
            host.rewatch();
            cx.emit(AcpHostEvent::Config {
                chat,
                options: loaded.config_options.unwrap_or_default(),
                modes: loaded.modes,
            });
            match (&host.auth, running.agent.auth_state()) {
                (Some(told), Some(now)) if *told == now => cx.emit(AcpHostEvent::State {
                    chat,
                    state: Some(now),
                }),
                _ => host.check_auth(cx),
            }
        })
        .map_err(|_| gone())?;
        Ok(session)
    }

    /// Sets `chat`'s configuration option `config` to `value`
    /// (`session/set_config_option`): it applies from the next prompt. The
    /// task gives the options as they now are.
    pub(crate) fn set_config_option(
        &mut self,
        chat: ChatId,
        config: SessionConfigId,
        value: SessionConfigValueId,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<Vec<SessionConfigOption>, AgentState>> {
        let (agent, session) = match self.loaded(chat) {
            Ok(loaded) => loaded,
            Err(state) => return Task::ready(Err(state)),
        };
        cx.background_spawn(async move {
            (agent
                .client()
                .set_config_option(session, config, value)
                .await)
                .map_err(|error| AgentState::from_error(&error))
        })
    }

    /// Sets `chat`'s mode (`session/set_mode`): it applies from the next
    /// prompt.
    pub(crate) fn set_mode(
        &mut self,
        chat: ChatId,
        mode: SessionModeId,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<(), AgentState>> {
        let (agent, session) = match self.loaded(chat) {
            Ok(loaded) => loaded,
            Err(state) => return Task::ready(Err(state)),
        };
        cx.background_spawn(async move {
            (agent.client().set_mode(session, mode).await)
                .map_err(|error| AgentState::from_error(&error))
        })
    }

    /// `chat`'s agent and session, when its session is open in the running
    /// adapter.
    fn loaded(&self, chat: ChatId) -> Result<(ClaudeAgent, SessionId), AgentState> {
        let open = (self.chats.get(&chat))
            .filter(|open| !open.closed)
            .ok_or_else(|| not_a_chat(chat))?;
        match &self.slot {
            Slot::Running { running, .. } if running.generation == open.generation => {
                Ok((running.agent.clone(), open.session.clone()))
            }
            _ => Err(disconnected()),
        }
    }

    /// Sends `prompt` as `chat`'s next turn: the adapter respawned and the
    /// session loaded if it went, Update lane, the turn, and the freeze of
    /// its revision once the response is in. The host's own task runs it,
    /// whatever becomes of the task this gives, which ends after that
    /// freeze, with the turn's stop reason.
    pub(crate) fn prompt(
        &mut self,
        chat: ChatId,
        prompt: Vec<ContentBlock>,
        cx: &mut Context<AcpHost>,
    ) -> Task<Result<StopReason, AgentState>> {
        let Some(open) = self.chats.get_mut(&chat).filter(|open| !open.closed) else {
            return Task::ready(Err(not_a_chat(chat)));
        };
        if open.turn.is_some() {
            return Task::ready(Err(turn_running(chat)));
        }
        let (stop, stops) = mpsc::unbounded();
        open.turn = Some(Turn {
            stop,
            stopped: false,
            disconnected: false,
        });
        let serial = open.serial;
        let adapter = self.adapter(cx);
        let (done, ended) = oneshot::channel();
        cx.spawn(async move |this, cx| {
            let mut started = false;
            let result = AcpHost::turn(
                &this,
                chat,
                serial,
                adapter,
                prompt,
                stops,
                &mut started,
                cx,
            )
            .await;
            // The turn's updates, all of them, before its end.
            this.update(cx, |host, cx| host.deliver(cx)).ok();
            AcpHost::end_turn(&this, chat, serial, started, cx).await;
            done.send(result).ok();
        })
        .detach();
        cx.background_spawn(async move { ended.await.unwrap_or_else(|_| Err(gone())) })
    }

    /// `chat`'s turn as its task finds it, on spawn `generation` under
    /// `settings`: `Err` once the chat is gone, or opened again since, or
    /// that spawn is no longer the adapter; `None` once stopped or closed.
    fn turn_at(
        &self,
        chat: ChatId,
        serial: u64,
        generation: u64,
        settings: &AgentSettings,
    ) -> Result<Option<TurnAt>, AgentState> {
        let open = (self.chats.get(&chat))
            .filter(|open| open.serial == serial)
            .ok_or_else(gone)?;
        let turn = open.turn.as_ref().ok_or_else(gone)?;
        if turn.stopped || open.closed {
            return Ok(None);
        }
        if self.running_generation() != Some(generation) {
            return Err(disconnected());
        }
        Ok(Some(TurnAt {
            loaded: open.generation == generation && open.settings.as_ref() == Some(settings),
            respawned: open.generation != generation,
            root: open.root.clone(),
            lane: open.lane,
            worktree: open.worktree.clone(),
            session: open.session.clone(),
        }))
    }

    /// [`AcpHost::prompt`]'s task up to the response: `started` once the
    /// lane's turn started, so its end freezes it. Stopped before the
    /// prompt is sent, it never is.
    #[allow(clippy::too_many_arguments)]
    async fn turn(
        this: &WeakEntity<AcpHost>,
        chat: ChatId,
        serial: u64,
        adapter: Starting,
        prompt: Vec<ContentBlock>,
        stops: mpsc::UnboundedReceiver<()>,
        started: &mut bool,
        cx: &mut AsyncApp,
    ) -> Result<StopReason, AgentState> {
        let stopped = Ok(StopReason::Cancelled);
        let running = adapter.await?;
        let generation = running.generation;
        let workbench =
            (this.read_with(cx, |host, _| host.workbench.clone())).map_err(|_| gone())?;
        let mut updated = false;
        // Each pass checks the turn afresh after a wait: loads the session
        // again if it isn't loaded under this spawn and the settings as
        // they are, then brings the user's tree in; the pass that needs
        // neither sends the prompt, with no wait from its check.
        let at = loop {
            let at = this
                .update(cx, |host, cx| {
                    host.turn_at(chat, serial, generation, &agent_settings(cx))
                })
                .map_err(|_| gone())??;
            let Some(at) = at else {
                return stopped;
            };
            if !at.loaded {
                let dirs = AgentLane {
                    root: at.root.clone(),
                    worktree: at.worktree.clone(),
                };
                let settings = this
                    .update(cx, |_, cx| {
                        let settings = agent_settings(cx);
                        running.agent.set_settings(settings.clone());
                        settings
                    })
                    .map_err(|_| gone())?;
                let reloading = |host: &mut AcpHost, on: bool| {
                    if let Some(open) = (host.chats.get_mut(&chat)).filter(|o| o.serial == serial) {
                        open.reloading = on;
                        // Unknown until the load is answered.
                        if on {
                            open.settings = None;
                        }
                    }
                };
                this.update(cx, |host, _| reloading(host, true))
                    .map_err(|_| gone())?;
                let loaded = (running.agent)
                    .load_session(at.session.clone(), &dirs)
                    .await;
                this.update(cx, |host, cx| {
                    // The replay, dropped, before the reload's end: none of
                    // it lands in the turn.
                    host.deliver(cx);
                    reloading(host, false)
                })
                .map_err(|_| gone())?;
                let loaded = loaded?;
                this.update(cx, |host, cx| {
                    if host.running_generation() != Some(generation) {
                        return Err(disconnected());
                    }
                    let open = (host.chats.get_mut(&chat))
                        .filter(|open| open.serial == serial)
                        .ok_or_else(gone)?;
                    open.generation = generation;
                    open.settings = Some(settings);
                    cx.emit(AcpHostEvent::Config {
                        chat,
                        options: loaded.config_options.unwrap_or_default(),
                        modes: loaded.modes,
                    });
                    let going =
                        !open.closed && open.turn.as_ref().is_some_and(|turn| !turn.stopped);
                    let (root, lane) = (open.root.clone(), open.lane);
                    host.rewatch();
                    host.check_auth(cx);
                    if at.respawned && going {
                        end_or_reopen(&host.workbench, &root, lane, LaneEvent::Reopened, cx);
                    }
                    Ok(())
                })
                .map_err(|_| gone())??;
                continue;
            }
            if !updated {
                // Update lane, where its preconditions hold; otherwise the
                // prompt goes to the lane's tree as it is.
                let update = workbench
                    .update(cx, |workbench, cx| {
                        lanes_of(workbench, &at.root)
                            .then(|| workbench.bring_into_lane(at.lane, cx))
                    })
                    .map_err(|_| gone())?
                    .ok_or_else(gone)?;
                if let Err(refused) = update.await {
                    log::debug!(
                        "Claude Agent lane {}: not updated: {refused:?}",
                        at.lane.get()
                    );
                }
                updated = true;
                continue;
            }
            break at;
        };
        // No wait since `at` was taken.
        this.update(cx, |host, cx| {
            let workbench = host.workbench.upgrade().ok_or_else(gone)?;
            workbench.update(cx, |workbench, cx| {
                if !lanes_of(workbench, &at.root) {
                    return Err(gone());
                }
                // An ended lane with hunks undecided (the adapter went, or
                // the chat was resumed) is reopened as its turn proceeds:
                // a turn can't start on an Abandoned lane.
                let state = workbench
                    .lanes
                    .read(cx)
                    .lane(at.lane)
                    .map(|lane| lane.state);
                if state == Some(LaneState::Abandoned) {
                    workbench.lane_turn(at.lane, LaneEvent::Reopened, cx);
                }
                workbench.lane_turn(at.lane, LaneEvent::TurnStarted, cx);
                Ok(())
            })?;
            running.agent.set_settings(agent_settings(cx));
            Ok(())
        })
        .map_err(|_| gone())??;
        *started = true;
        let response = prompt_or_stop(&running.agent, at.session, prompt, stops).await;
        response.map(|response| response.stop_reason)
    }

    /// [`AcpHost::prompt`]'s task after the response: the turn's revision
    /// frozen, if it started and its chat and root are still the window's
    /// (trusted: freezing runs git); then the turn ends, and the lane too if
    /// the chat closed or the adapter went meanwhile.
    async fn end_turn(
        this: &WeakEntity<AcpHost>,
        chat: ChatId,
        serial: u64,
        started: bool,
        cx: &mut AsyncApp,
    ) {
        let frozen = this.update(cx, |host, cx| {
            let open = (host.chats.get(&chat)).filter(|open| started && open.serial == serial)?;
            let (root, lane) = (open.root.clone(), open.lane);
            host.workbench.upgrade()?.update(cx, |workbench, cx| {
                (lanes_of(workbench, &root) && workbench.root_trusted())
                    .then(|| workbench.end_worktree_turn(lane, cx))
            })
        });
        if let Ok(Some(frozen)) = frozen {
            frozen.await;
        }
        this.update(cx, |host, cx| {
            let Some(open) = (host.chats.get_mut(&chat)).filter(|open| open.serial == serial)
            else {
                return;
            };
            let turn = open.turn.take();
            let closed = open.closed;
            let end = closed || turn.is_some_and(|turn| turn.disconnected);
            let (root, lane) = (open.root.clone(), open.lane);
            // Asks left over answer `Cancelled` with the turn.
            host.close_asks(chat, Decider::Hard, cx);
            if end {
                end_lane(&host.workbench, &root, lane, cx);
            }
            if closed && let Some(open) = host.chats.remove(&chat) {
                host.close_session(open.generation, open.session, cx);
            }
        })
        .ok();
    }

    /// Stop: `chat`'s turn is stopped (`session/cancel` once its prompt is
    /// sent; before, it never is), and its asks answered `Cancelled`. The
    /// turn ends when its response comes.
    pub(crate) fn cancel(&mut self, chat: ChatId, cx: &mut Context<AcpHost>) {
        let Some(open) = self.chats.get_mut(&chat) else {
            return;
        };
        if let Some(turn) = &mut open.turn {
            turn.stopped = true;
            turn.stop.unbounded_send(()).ok();
        }
        self.close_asks(chat, Decider::User, cx);
    }

    /// `chat` closed: its asks are answered `Cancelled`, its "Allow for
    /// this chat" answers forgotten, its session closed and its lane ended
    /// (left for review if it has hunks pending). A turn running is
    /// stopped, and they go once its revision is frozen. A chat still
    /// opening has what it made undone.
    pub(crate) fn close_chat(&mut self, chat: ChatId, cx: &mut Context<AcpHost>) {
        self.opening.remove(&chat);
        self.policy.forget_chat(chat);
        let Some(open) = self.chats.get_mut(&chat) else {
            return;
        };
        if open.turn.is_some() {
            open.closed = true;
            self.cancel(chat, cx);
            return;
        }
        self.close_asks(chat, Decider::User, cx);
        if let Some(open) = self.chats.remove(&chat) {
            end_lane(&self.workbench, &open.root, open.lane, cx);
            self.close_session(open.generation, open.session, cx);
        }
    }

    /// Closes `session`, opened under spawn `generation`, if that's still
    /// the adapter: it leaves the adapter's open sessions at once, and stays
    /// in `closing` until `session/close` is answered, which the [`Done`]
    /// tells; a load of it waits for that.
    fn close_session(
        &mut self,
        generation: u64,
        session: SessionId,
        cx: &mut Context<AcpHost>,
    ) -> Option<Done> {
        let Slot::Running { running, .. } = &self.slot else {
            return None;
        };
        if running.generation != generation {
            return None;
        }
        let closing = running.agent.close_session(session.clone());
        // Its settings files unwatched, unless another session reads them.
        self.rewatch();
        self.closes += 1;
        let token = self.closes;
        let (over, closed) = done();
        self.closing
            .insert(session.clone(), (token, closed.clone()));
        cx.spawn(async move |this, cx| {
            if let Err(error) = closing.await {
                log::debug!("Claude Agent: session/close failed: {error:?}");
            }
            this.update(cx, |host, _| {
                if (host.closing.get(&session)).is_some_and(|(at, _)| *at == token) {
                    host.closing.remove(&session);
                }
            })
            .ok();
            drop(over);
        })
        .detach();
        Some(closed)
    }

    /// The agent settings changed: the profile each session gets is
    /// rebuilt from them, and a session whose profile changed is loaded
    /// again before its next prompt. An adapter still initializing gets
    /// them too, before any session opens.
    fn settings_changed(&mut self, cx: &mut Context<AcpHost>) {
        match &self.slot {
            Slot::Running { running, .. } => running.agent.set_settings(agent_settings(cx)),
            Slot::Starting {
                agent: Some(agent), ..
            } => agent.set_settings(agent_settings(cx)),
            Slot::Starting { agent: None, .. } | Slot::Idle => {}
        }
    }

    /// The root or its trust may have changed: an adapter whose root is no
    /// longer the window's trusted root is shut down.
    fn folder_changed(&mut self, cx: &mut Context<AcpHost>) {
        let Some(root) = &self.root else {
            return;
        };
        if self.trusted_root(cx).as_ref() != Some(root) {
            self.shut_down(None, cx);
        }
    }

    /// Shuts the adapter down (record § 9), starting or running: running
    /// turns cancelled, asks answered `Cancelled`, then the sessions closed
    /// and the process group killed; each chat's lane ends (while the
    /// window's root is still its own), and the chats with it. Chats still
    /// opening are undone by their tasks, and turns' tasks find their chat
    /// gone and touch nothing.
    fn shut_down(&mut self, state: Option<AgentState>, cx: &mut Context<AcpHost>) {
        self.generation += 1;
        self.root = None;
        self.auth = None;
        self.opening.clear();
        let slot = std::mem::replace(&mut self.slot, Slot::Idle);
        let turns: Vec<SessionId> = (self.chats.values())
            .filter(|chat| chat.turn.is_some())
            .map(|chat| chat.session.clone())
            .collect();
        let ids: Vec<ChatId> = self.chats.keys().copied().collect();
        for id in &ids {
            self.close_asks(*id, Decider::Hard, cx);
        }
        let chats: Vec<(ChatId, Chat)> = self.chats.drain().collect();
        for (id, chat) in &chats {
            self.policy.forget_chat(*id);
            if !chat.closed {
                cx.emit(AcpHostEvent::State {
                    chat: *id,
                    state: state.clone(),
                });
            }
            end_lane(&self.workbench, &chat.root, chat.lane, cx);
        }
        match slot {
            Slot::Running { running, .. } => detach_shutdown(running.agent, turns, cx),
            Slot::Starting {
                agent: Some(agent), ..
            } => detach_shutdown(agent, Vec::new(), cx),
            // Its spawn is shut down as it connects.
            Slot::Starting { agent: None, .. } | Slot::Idle => {}
        }
    }

    /// Spawn `generation`'s connection ended: if it is still the adapter,
    /// it crashed or exited. Each chat's lane is abandoned, a chat with a
    /// turn running once its task has frozen the revision; the chats are
    /// told, with the adapter's last stderr lines, and each one's next
    /// prompt respawns the adapter and loads its session again.
    fn ended(&mut self, generation: u64, cx: &mut Context<AcpHost>) {
        if generation != self.generation {
            return;
        }
        // What it sent before it went, to the chats it was for, before
        // they're told it went.
        self.deliver(cx);
        self.generation += 1;
        self.auth = None;
        let epoch = self.generation;
        // Its process may live on with its stdout closed: its group is
        // killed.
        let process = match std::mem::replace(&mut self.slot, Slot::Idle) {
            Slot::Running { running, .. } => {
                detach_shutdown(running.agent, Vec::new(), cx);
                running.process
            }
            Slot::Starting { agent, .. } => {
                if let Some(agent) = agent {
                    detach_shutdown(agent, Vec::new(), cx);
                }
                None
            }
            Slot::Idle => None,
        };
        let ids: Vec<ChatId> = self.chats.keys().copied().collect();
        let mut told = Vec::new();
        for id in ids {
            self.close_asks(id, Decider::Hard, cx);
            let Some(chat) = self.chats.get_mut(&id) else {
                continue;
            };
            match &mut chat.turn {
                Some(turn) => turn.disconnected = true,
                None => end_lane(&self.workbench, &chat.root, chat.lane, cx),
            }
            if !chat.closed {
                told.push((id, chat.serial));
            }
        }
        cx.spawn(async move |this, cx| {
            let stderr = match process {
                Some(process) => {
                    process.stderr_finished(STDERR_WAIT).await;
                    process.stderr_tail()
                }
                None => Vec::new(),
            };
            this.update(cx, |host, cx| host.disconnected(epoch, told, stderr, cx))
                .ok();
        })
        .detach();
    }

    /// Tells `told`, `(chat, its opening)`, that the adapter went, with its
    /// last stderr lines, unless that's obsolete: the adapter respawned or
    /// was shut down since the disconnection (`epoch`), or the chat closed
    /// or was opened again.
    fn disconnected(
        &mut self,
        epoch: u64,
        told: Vec<(ChatId, u64)>,
        stderr: Vec<String>,
        cx: &mut Context<AcpHost>,
    ) {
        if self.generation != epoch {
            return;
        }
        for (chat, serial) in told {
            let open = self.chats.get(&chat);
            if open.is_some_and(|open| open.serial == serial && !open.closed) {
                cx.emit(AcpHostEvent::State {
                    chat,
                    state: Some(AgentState::Disconnected {
                        stderr: stderr.clone(),
                    }),
                });
            }
        }
    }
}

/// How long a disconnection waits for the adapter's last stderr lines.
const STDERR_WAIT: Duration = Duration::from_secs(2);

/// Whether `workbench`'s lanes are still `root`'s: once its root is
/// another, its store holds that root's lanes, and a lane id of the old
/// one names another lane.
fn lanes_of(workbench: &Workbench, root: &Path) -> bool {
    workbench.root() == Some(root)
}

/// Ends `root`'s lane `lane`, if the window's lanes are still `root`'s.
fn end_lane(workbench: &WeakEntity<Workbench>, root: &Path, lane: LaneId, cx: &mut App) {
    end_or_reopen(workbench, root, lane, LaneEvent::Ended, cx);
}

/// `event` for `root`'s lane `lane`, if the window's lanes are still
/// `root`'s.
fn end_or_reopen(
    workbench: &WeakEntity<Workbench>,
    root: &Path,
    lane: LaneId,
    event: LaneEvent,
    cx: &mut App,
) {
    if let Some(workbench) = workbench.upgrade() {
        workbench.update(cx, |workbench, cx| {
            if lanes_of(workbench, root) {
                workbench.lane_turn(lane, event, cx);
            }
        });
    }
}

/// Closes `session`, a session no record names yet: it leaves `agent`'s
/// open sessions at once, and `session/close` is sent in the background.
fn close_session(agent: &ClaudeAgent, session: SessionId, cx: &App) {
    let closing = agent.close_session(session);
    cx.background_spawn(async move {
        if let Err(error) = closing.await {
            log::debug!("Claude Agent: session/close failed: {error:?}");
        }
    })
    .detach();
}

/// Sends `prompt` and waits for its response; a stop received meanwhile
/// sends `session/cancel` once the turn is running, as `prompt` may first
/// load the session again.
async fn prompt_or_stop(
    agent: &ClaudeAgent,
    session: SessionId,
    prompt: Vec<ContentBlock>,
    mut stops: mpsc::UnboundedReceiver<()>,
) -> Result<PromptResponse, AgentState> {
    let mut response = pin!(agent.prompt(session.clone(), prompt));
    let mut stopping = false;
    let mut cancel: Option<BoxFuture<'static, ()>> = None;
    poll_fn(|cx| {
        if let Poll::Ready(response) = response.as_mut().poll(cx) {
            return Poll::Ready(response);
        }
        // A closed channel is a stop too: the chat went.
        if !stopping && stops.poll_next_unpin(cx).is_ready() {
            stopping = true;
        }
        // Stopped before the prompt was admitted (a load of the session
        // fe-acp sends first may be under way): it never is (carried F5).
        if stopping && cancel.is_none() && !agent.client().turn_running(&session) {
            return Poll::Ready(Ok(PromptResponse::new(StopReason::Cancelled)));
        }
        if stopping && cancel.is_none() {
            let (agent, session) = (agent.clone(), session.clone());
            cancel = Some(
                async move {
                    if let Err(error) = agent.cancel(session).await {
                        log::warn!("Claude Agent: cancel failed: {error}");
                    }
                }
                .boxed(),
            );
        }
        if let Some(sending) = &mut cancel
            && sending.poll_unpin(cx).is_ready()
        {
            // Sent: never again.
            cancel = Some(futures::future::pending().boxed());
        }
        Poll::Pending
    })
    .await
}

/// Shuts `agent` down in the background: `turns` cancelled first, then
/// fe-acp's shutdown.
fn detach_shutdown(agent: ClaudeAgent, turns: Vec<SessionId>, cx: &mut App) {
    cx.background_spawn(async move {
        for session in turns {
            if let Err(error) = agent.cancel(session).await {
                log::debug!("Claude Agent: cancel at shutdown failed: {error}");
            }
        }
        agent.shutdown().await;
    })
    .detach();
}

/// The state of a request whose host, chat or window went meanwhile.
fn gone() -> AgentState {
    AgentState::Failed {
        details: "the window or its folder changed".into(),
    }
}

/// The state of a turn whose adapter went meanwhile.
fn disconnected() -> AgentState {
    AgentState::Disconnected { stderr: Vec::new() }
}

fn untrusted() -> AgentState {
    AgentState::Failed {
        details: "Claude Agent runs only in a trusted folder".into(),
    }
}

/// The state of a saved chat whose lane is no longer its own.
fn unresumable(lane: LaneId) -> AgentState {
    AgentState::Failed {
        details: format!("lane {} is no longer this chat's", lane.get()),
    }
}

/// Whether `saved`'s lane is still a Claude Agent lane with its worktree.
fn lane_kept(workbench: &Workbench, saved: &Saved, cx: &App) -> bool {
    let store = workbench.lanes.read(cx);
    let agent = (store.lane(saved.lane)).is_some_and(|lane| &*lane.agent == CLAUDE_AGENT);
    let worktree =
        (store.worktree(saved.lane)).is_some_and(|worktree| worktree.refs.path == saved.worktree);
    agent && worktree && saved.worktree.is_dir()
}

/// Whether `root` is in a git repository: it or a folder above it has a
/// `.git`. Claude Agent works only there (record § 4).
pub(crate) fn in_git_repository(root: &Path) -> bool {
    root.ancestors().any(|dir| dir.join(".git").exists())
}

fn not_a_chat(chat: ChatId) -> AgentState {
    AgentState::Failed {
        details: format!("{chat} isn't a Claude Agent chat"),
    }
}

fn turn_running(chat: ChatId) -> AgentState {
    AgentState::Failed {
        details: format!("{chat} has a turn running"),
    }
}

/// What to send back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The `allow_once` option.
    AllowOnce,
    /// The `reject_once` option, or `Cancelled` when none is offered.
    RejectOnce,
    /// An offered option, picked as is: its id. Never an `allow_always`.
    Offered(String),
    /// `Cancelled`.
    Cancel,
}

/// Sends `answered`'s choice for `request` and records the audit line, once:
/// as answered, or `Cancelled` if that's what went instead ([`send`]). What
/// went.
fn settle(
    request: PermissionRequest,
    answered: Answered,
    destination: Option<&Destination>,
    cx: &mut App,
) -> Answered {
    let session = request.session_id().clone();
    let answered = match send(request, answered.choice.clone()) {
        Sent::Chosen => answered,
        Sent::Cancelled => answered.unsent(),
    };
    if let Some(destination) = destination {
        destination.record(&answered.entry(&session), cx);
    }
    answered
}

/// What [`send`] sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sent {
    /// The option chosen, or the `Cancelled` chosen.
    Chosen,
    /// `Cancelled` in its place: the request was cancelled meanwhile (a
    /// cancel of its turn, the connection's end), or the option chosen
    /// isn't one it offers.
    Cancelled,
}

/// Sends `choice` for `request`: what went. A `RejectOnce` with no reject
/// option offered goes as `Cancelled`, and says so.
fn send(request: PermissionRequest, choice: Choice) -> Sent {
    let option = |kind: PermissionOptionKind| {
        (request.options().iter())
            .find(|option| option.kind == kind)
            .map(|option| option.option_id.clone())
    };
    let picked = match &choice {
        Choice::AllowOnce => option(PermissionOptionKind::AllowOnce),
        Choice::RejectOnce => option(PermissionOptionKind::RejectOnce),
        Choice::Offered(id) => (request.options().iter())
            .find(|option| *option.option_id.0 == **id)
            .filter(|option| option.kind != PermissionOptionKind::AllowAlways)
            .map(|option| option.option_id.clone()),
        Choice::Cancel => None,
    };
    match picked {
        Some(option) => {
            if request.select(option) {
                Sent::Chosen
            } else {
                Sent::Cancelled
            }
        }
        None => {
            request.cancel();
            if choice == Choice::Cancel {
                Sent::Chosen
            } else {
                Sent::Cancelled
            }
        }
    }
}

/// A request answered: what is sent, and its audit line's fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Answered {
    pub(crate) choice: Choice,
    pub(crate) verdict: Verdict,
    pub(crate) by: Decider,
    pub(crate) class: Class,
    pub(crate) target: String,
}

impl Answered {
    /// Not sent as chosen ([`send`]): the request went `Cancelled`.
    pub(crate) fn unsent(self) -> Answered {
        Answered {
            choice: Choice::Cancel,
            verdict: Verdict::Cancelled,
            ..self
        }
    }

    fn entry(&self, session: &SessionId) -> Entry {
        Entry::new(
            CLAUDE_AGENT,
            &session.0,
            self.class,
            AuditTarget::Text(self.target.clone()),
            self.verdict,
            &self.by,
        )
    }
}

impl Triage {
    /// The request answered `Cancelled` by `by` instead, with its class and
    /// target.
    fn cancelled(self, by: Decider) -> Answered {
        let (class, target) = match self {
            Triage::Answer(answer) => (answer.class, answer.target),
            Triage::Ask { asked, prompt } => (asked.class, prompt.target),
        };
        Answered {
            choice: Choice::Cancel,
            verdict: Verdict::Cancelled,
            by,
            class,
            target,
        }
    }
}

/// A permission request, triaged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Triage {
    /// Decided without the user.
    Answer(Answered),
    /// Asked of the user: `asked` is the policy's request, for "Allow for
    /// this chat".
    Ask {
        asked: Request,
        prompt: PermissionPrompt,
    },
}

/// The tool a call names: its `name`, `_meta.claudeCode.toolName`, or its
/// title (whole, or its first word). Any of them naming
/// [`SANDBOX_NETWORK_ACCESS`] makes it that, whatever the others say.
fn tool_names(call: &ToolCallUpdate) -> Vec<String> {
    let mut names = Vec::new();
    names.extend(call.fields.name.clone());
    let meta = (call.meta.as_ref())
        .and_then(|meta| meta.get("claudeCode"))
        .and_then(|claude| claude.get("toolName"))
        .and_then(Value::as_str);
    names.extend(meta.map(str::to_owned));
    if let Some(title) = &call.fields.title {
        names.push(title.trim().to_owned());
        names.extend(title.split_whitespace().next().map(str::to_owned));
    }
    names
}

/// A string field of the call's raw input, the first of `keys` present.
fn input(call: &ToolCallUpdate, keys: &[&str]) -> Option<String> {
    let raw = call.fields.raw_input.as_ref()?;
    keys.iter()
        .find_map(|key| raw.get(*key).and_then(Value::as_str))
        .map(str::to_owned)
}

/// The host in a network request's raw input: `host`, `hostname`,
/// `domain` or a `url`'s, without scheme, credentials, path or port.
fn network_host(call: &ToolCallUpdate) -> Option<String> {
    let raw = input(call, &["host", "hostname", "domain", "url"])?;
    let rest = raw.split_once("://").map_or(raw.as_str(), |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or(bracketed)
    } else if authority.matches(':').count() == 1 {
        authority.split(':').next().unwrap_or(authority)
    } else {
        authority
    };
    Some(host.trim().to_owned())
}

/// The paths a file tool's call names: its locations, and `file_path`,
/// `notebook_path` or `path` in its raw input, made absolute against the
/// worktree, as written.
fn call_paths(call: &ToolCallUpdate, worktree: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = (call.fields.locations.iter().flatten())
        .map(|location| location.path.clone())
        .collect();
    paths.extend(input(call, &["file_path", "notebook_path", "path"]).map(PathBuf::from));
    (paths.into_iter())
        .map(|path| worktree.join(path))
        .collect()
}

/// Where `path` really is, by the chat's own walk
/// ([`chat_context::resolve`]): each link followed as it's reached, before
/// a `..` after it applies. `None` when that can't be established.
fn resolve(path: &Path) -> Option<PathBuf> {
    chat_context::resolve(path).ok()
}

/// Whether `path` resolves inside `worktree` ([`resolve`]): never when
/// either can't be resolved.
fn inside(worktree: &Path, path: &Path) -> bool {
    match (resolve(worktree), resolve(path)) {
        (Some(worktree), Some(path)) => path.starts_with(worktree),
        _ => false,
    }
}

/// Whether the deny list refuses `path`, by the name it's given or the
/// file it resolves to: `.env*`, `id_*`, `*.pem`, `*.key`, or anything
/// under a `.git`.
fn deny_listed(path: &Path) -> bool {
    let named = |path: &Path| {
        path.components()
            .any(|component| matches!(component, Component::Normal(name) if name == ".git"))
            || chat_context::refusal(path.parent(), path).is_some()
    };
    named(path) || named(&normalize_lexical(path)) || resolve(path).is_some_and(|to| named(&to))
}

/// Decides a permission request (record §§ 3 and 7, and § 14 F7), for
/// chat `chat` whose worktree is `worktree`:
///
/// 1. A `SandboxNetworkAccess` request is refused for a loopback host, and
///    otherwise always asked, with no "Allow for this chat".
/// 2. A request with no `allow_once` option (`ExitPlanMode`'s choices) is
///    asked with its own options, class `other`, unless `other` is `deny`.
/// 3. A file write outside the worktree, or on a deny-list path, and a
///    read of a deny-list path, are refused.
/// 4. Otherwise the policy decides: `allow` selects `allow_once`, `deny`
///    `reject_once`, and `ask` asks.
pub(crate) fn triage(
    call: &ToolCallUpdate,
    options: &[PermissionOption],
    chat: ChatId,
    worktree: &Path,
    policy: &Policy,
) -> Triage {
    let names = tool_names(call);
    let title = (call.fields.title.clone())
        .or_else(|| names.first().cloned())
        .unwrap_or_else(|| call.tool_call_id.0.to_string());
    let answer = |choice, verdict, by, class, target: String| {
        Triage::Answer(Answered {
            choice,
            verdict,
            by,
            class,
            target,
        })
    };
    if names.iter().any(|name| name == SANDBOX_NETWORK_ACCESS) {
        let host = network_host(call);
        let target = host.clone().unwrap_or_else(|| title.clone());
        if host.as_deref().is_some_and(|host| {
            host.is_empty() || is_loopback_host(host) || could_be_loopback(host)
        }) {
            return answer(
                Choice::RejectOnce,
                Verdict::Deny,
                Decider::Hard,
                Class::Other,
                target,
            );
        }
        let asked = Request::network(chat, target.clone());
        let mut prompt = PermissionPrompt::new(Class::Other, target);
        prompt.choices = PermissionChoices::Once;
        return Triage::Ask { asked, prompt };
    }
    let allow_once = (options.iter()).any(|option| option.kind == PermissionOptionKind::AllowOnce);
    if !allow_once {
        let asked = Request::plain(chat, Class::Other, title.clone());
        if policy.decide(&asked) == Level::Deny {
            return answer(
                Choice::RejectOnce,
                Verdict::Deny,
                Decider::Policy,
                Class::Other,
                title,
            );
        }
        let offered = (options.iter())
            .filter(|option| option.kind != PermissionOptionKind::AllowAlways)
            .map(|option| OfferedOption {
                id: option.option_id.0.to_string(),
                label: option.name.clone(),
            })
            .collect();
        let mut prompt = PermissionPrompt::new(Class::Other, title);
        prompt.choices = PermissionChoices::Offered(offered);
        return Triage::Ask { asked, prompt };
    }
    let known = (names.iter()).find_map(|name| {
        (CLAUDE_TOOLS.iter())
            .find(|(tool, _)| tool == name)
            .map(|(_, class)| *class)
    });
    let class = match known {
        Some(ToolClass::Read) => Class::Read,
        Some(ToolClass::Search) => Class::Search,
        Some(ToolClass::ProposeEdit) => Class::ProposeEdit,
        Some(ToolClass::RunCommand) => Class::RunCommand,
        Some(ToolClass::Fetch) => Class::Fetch,
        Some(ToolClass::None) => Class::Other,
        None => match call.fields.kind {
            Some(ToolKind::Read) => Class::Read,
            Some(ToolKind::Search) => Class::Search,
            Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => Class::ProposeEdit,
            Some(ToolKind::Execute) => Class::RunCommand,
            Some(ToolKind::Fetch) => Class::Fetch,
            _ => Class::Other,
        },
    };
    let paths = call_paths(call, worktree);
    let shown = |paths: &[PathBuf]| {
        (paths.first())
            .map(|path| normalize_lexical(path).display().to_string())
            .unwrap_or_else(|| title.clone())
    };
    let (asked, target) = match class {
        Class::ProposeEdit => {
            if paths.is_empty()
                || paths
                    .iter()
                    .any(|path| !inside(worktree, path) || deny_listed(path))
            {
                return answer(
                    Choice::RejectOnce,
                    Verdict::Deny,
                    Decider::Hard,
                    class,
                    shown(&paths),
                );
            }
            let target = shown(&paths);
            (Request::plain(chat, class, target.clone()), target)
        }
        Class::Read => {
            if paths.iter().any(|path| deny_listed(path)) {
                return answer(
                    Choice::RejectOnce,
                    Verdict::Deny,
                    Decider::Hard,
                    class,
                    shown(&paths),
                );
            }
            let target = shown(&paths);
            (Request::plain(chat, class, target.clone()), target)
        }
        Class::RunCommand => {
            let command = input(call, &["command"]).unwrap_or_else(|| title.clone());
            (Request::shell(chat, command.clone()), command)
        }
        Class::Search => {
            let pattern = input(call, &["pattern", "query"]).unwrap_or_else(|| title.clone());
            (Request::plain(chat, class, pattern.clone()), pattern)
        }
        Class::Fetch => {
            let target = input(call, &["url", "query"]).unwrap_or_else(|| title.clone());
            (Request::plain(chat, class, target.clone()), target)
        }
        Class::Other => (Request::plain(chat, class, title.clone()), title.clone()),
    };
    let (level, reason) = policy.decide_with_reason(&asked);
    match level {
        Level::Allow => answer(
            Choice::AllowOnce,
            Verdict::Allow,
            decider(reason),
            class,
            target,
        ),
        Level::Deny => answer(
            Choice::RejectOnce,
            Verdict::Deny,
            decider(reason),
            class,
            target,
        ),
        Level::Ask => {
            let mut prompt = PermissionPrompt::new(class, target);
            if class == Class::RunCommand {
                prompt.cwd = Some(worktree.display().to_string());
            }
            Triage::Ask { asked, prompt }
        }
    }
}

/// The user's `answer` to the ask about `asked`, which offered `options`.
/// "Allow for this chat" allows it once; [`remembers`] says whether it's
/// remembered once sent.
pub(crate) fn answered(
    asked: &Request,
    answer: &PermissionAnswer,
    options: &[PermissionOption],
) -> Answered {
    let target = match &asked.target {
        Target::Plain(text) => text.clone(),
        Target::Command(fe_chat::permissions::Command::Shell(text)) => text.clone(),
        Target::Command(fe_chat::permissions::Command::Argv { argv, .. }) => argv.join(" "),
        Target::SandboxNetworkAccess { host } => host.clone(),
    };
    let (choice, verdict) = match answer {
        PermissionAnswer::AllowOnce => (Choice::AllowOnce, Verdict::Allow),
        PermissionAnswer::AllowForChat => (Choice::AllowOnce, Verdict::Allow),
        PermissionAnswer::Deny => (Choice::RejectOnce, Verdict::Deny),
        PermissionAnswer::Option(id) => {
            let kind = (options.iter())
                .find(|option| *option.option_id.0 == **id)
                .map(|option| option.kind);
            let verdict = match kind {
                Some(PermissionOptionKind::AllowOnce) => Verdict::Allow,
                Some(PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways) => {
                    Verdict::Deny
                }
                // `ExitPlanMode`'s mode choices, and anything else picked.
                _ => Verdict::Allow,
            };
            (Choice::Offered(id.clone()), verdict)
        }
        PermissionAnswer::Stopped => (Choice::Cancel, Verdict::Cancelled),
    };
    Answered {
        choice,
        verdict,
        by: Decider::User,
        class: asked.class,
        target,
    }
}

/// Whether `answer` to the ask about `asked` is remembered for the chat:
/// "Allow for this chat", never for a `SandboxNetworkAccess` request.
pub(crate) fn remembers(asked: &Request, answer: &PermissionAnswer) -> bool {
    matches!(answer, PermissionAnswer::AllowForChat)
        && !matches!(asked.target, Target::SandboxNetworkAccess { .. })
}

/// The files a [`ConfigWatcher`] watches for the settings `paths`: each,
/// and a directory's entries, so editing a drop-in is seen at once. One
/// added or removed changes the directory itself, which the watcher sees
/// at its reconcile, within seconds.
fn watch_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        files.push(path.clone());
        if let Ok(listing) = std::fs::read_dir(path) {
            let mut entries: Vec<PathBuf> = listing.flatten().map(|entry| entry.path()).collect();
            entries.sort();
            files.extend(entries);
        }
    }
    files
}
