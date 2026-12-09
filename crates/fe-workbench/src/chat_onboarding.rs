//! The chat's chooser (T839, Claude Code onboarding card 1): while a chat
//! can't send and has no turns, its view shows two ways to chat, each with
//! its real state, and a link to the agent settings
//! (`fe_chat_view::setup`; decision record
//! `docs/decisions/f54h7bxs7n-chat-chooser.md`).
//!
//! - **Claude Agent** ("Uses your installed Claude Code and its own
//!   login"): unavailable, with why, outside a trusted git folder (the
//!   agents record, §§ 5 and 9); else what fe-acp's preflight found:
//!   checking, ready with the versions, or what's missing or too old.
//! - **Claude (API key)**: ready with a key; without one its button is Set
//!   API Key, which the panel already answers (`chat.set_api_key`).
//!
//! Choosing a ready row sets the header's Agent choice
//! (`ChatPanel::choose_agent`); so does choosing the Claude Agent row that
//! needs setup, whose chat then shows the guided setup in the chooser's
//! place ([`crate::chat_setup`], T840): the steps the preflight found to
//! take, and Retry, which runs it again. The link opens the Settings tab
//! (there is no opening it at a key yet; the decision record says so).
//!
//! One [`ChatOnboarding`] per workbench reaches each [`ChatView`] made in
//! its window (`observe_new`), so the panel is untouched. The preflight runs
//! on the background executor whenever a chooser opens (a view comes to
//! want one: a new empty chat, a key gone) in a folder Claude Agent can
//! use, or the folder comes to offer it; on Check Again; and when
//! `agents.claude_code` changes after it ran. So installing or removing a
//! program shows in the next chooser. A view with a provider never shows
//! the chooser; a hosted (Claude Agent) view shows it once the preflight
//! failed or Claude Agent stopped being offered, and while a check runs,
//! whatever an earlier one found: an empty one's composer stays closed
//! until the check for things as they are now says it works.
//!
//! `chat.setup` asks for the chooser ([`ChatOnboarding::ask`], T841):
//! any view then shows it, until a row is chosen or it's closed.

use std::{collections::HashMap, ffi::OsString, path::PathBuf, rc::Rc};

use fe_acp::preflight::{self, Preflight, PreflightEnv, Report, Version};
use fe_chat::ChatKind;
use fe_chat_view::{ChatSetup, ChatView, SetupAction, SetupEvent, SetupRow, SetupState, StepEvent};
use fe_config::agent_settings::ClaudeCodeSettings;
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Global, SharedString, Subscription, Task,
    WeakEntity, Window,
};
use kiln_l10n::{tr, verbatim};

use crate::{
    RootChanged, TrustChanged, Workbench, acp_host::in_git_repository, agent_command,
    chat_panel::has_key, chat_setup, chat_tool_loop::agent_settings,
};

/// The Claude Agent row's id.
pub(crate) const AGENT_ROW: &str = verbatim!("claude-agent");

/// The API key row's id.
pub(crate) const API_ROW: &str = verbatim!("api-key");

/// Starts a preflight with these settings: its answer, when it has one.
pub(crate) type RunPreflight = dyn Fn(ClaudeCodeSettings, &App) -> Task<Preflight>;

/// How the preflight runs: on this machine, or a test's answer, when the
/// test says.
#[derive(Clone)]
pub(crate) struct PreflightRunner(pub(crate) Rc<RunPreflight>);

impl Global for PreflightRunner {}

impl PreflightRunner {
    /// fe-acp's preflight on the login shell's `PATH`, as the session host
    /// finds the programs it launches, on the background executor.
    #[cfg(not(test))]
    fn system() -> PreflightRunner {
        PreflightRunner(Rc::new(|settings, cx| {
            cx.background_spawn(async move {
                preflight::check(&preflight_env(&settings), &preflight::SystemProbe)
            })
        }))
    }

    /// No fe-workbench test runs this machine's `claude`: both are found,
    /// versions unknown, unless the test sets its own.
    #[cfg(test)]
    fn system() -> PreflightRunner {
        PreflightRunner(Rc::new(|_, _| {
            Task::ready(Preflight {
                claude: found(None),
                adapter: found(None),
            })
        }))
    }

    fn of(cx: &App) -> PreflightRunner {
        cx.try_global::<PreflightRunner>()
            .cloned()
            .unwrap_or_else(PreflightRunner::system)
    }
}

/// A program found on the login `PATH` at `version`.
#[cfg(test)]
pub(crate) fn found(version: Option<Version>) -> Report {
    Report::Found {
        path: PathBuf::from("/bin/true"),
        source: preflight::Source::LoginPath,
        version,
    }
}

/// What the preflight is told: the configured paths, the login shell's
/// `PATH`, home, and the mise and Homebrew places. Runs the login shell the
/// first time, so call it off the main thread.
#[cfg_attr(test, expect(dead_code, reason = "tests never run the real preflight"))]
pub(crate) fn preflight_env(settings: &ClaudeCodeSettings) -> PreflightEnv {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let login_path: Option<OsString> = agent_command::login_path();
    let mut env = PreflightEnv::new(home, login_path);
    env.configured_claude = settings.claude.clone();
    env.configured_adapter = settings.adapter.clone();
    env.mise_data_dir = std::env::var_os("MISE_DATA_DIR").map(PathBuf::from);
    env.homebrew_prefix = std::env::var_os("HOMEBREW_PREFIX").map(PathBuf::from);
    env
}

/// Whether the window's folder offers Claude Agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Offered,
    Untrusted,
    NotGit,
}

/// Each workbench's chooser, by the workbench's entity.
#[derive(Default)]
struct Onboardings(HashMap<EntityId, Entity<ChatOnboarding>>);

impl Global for Onboardings {}

/// A chat view made in the window.
struct Followed {
    view: WeakEntity<ChatView>,
    /// Its chooser's events.
    _events: Subscription,
    /// Its guided setup's events, and its state in place of the send.
    _steps: [Subscription; 2],
    /// Whether it wanted the chooser when last looked at: its chooser
    /// opens when this turns true.
    wanted: bool,
    /// Whether its chooser was asked for when last looked at.
    asked: bool,
}

/// A window's chooser: its chat views, the preflight's answer, and what
/// the rows are made from.
pub(crate) struct ChatOnboarding {
    workbench: WeakEntity<Workbench>,
    views: Vec<Followed>,
    /// What the last preflight to finish found.
    found: Option<Preflight>,
    /// The settings the last preflight ran with.
    checked: Option<ClaudeCodeSettings>,
    /// How many preflights were started: an older one's answer is dropped.
    checks: u64,
    /// The preflight under way.
    task: Option<Task<()>>,
    /// Where the folder stood when last looked at.
    place: Option<Place>,
    /// Whether a chooser asked for goes on to the chat the panel is still
    /// restoring.
    carry: bool,
    /// The epoch of the Claude Agent chat that was resuming when the
    /// chooser was asked for: its transcript replaces the view once the
    /// session loads, and the chooser goes with it.
    resume: Option<u64>,
    /// The Chat panel's changes (its key), once it exists.
    panel: Option<(EntityId, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

/// Has each chat view made in a workbench's window show the chooser.
pub(crate) fn init(cx: &mut App) {
    cx.set_global(Onboardings::default());
    cx.observe_new(|_: &mut ChatView, window, cx| {
        let Some(window) = window else {
            return;
        };
        let view = cx.entity().downgrade();
        // Its maker (the panel) is mid-update: after that's out.
        window.defer(cx, move |window, cx| {
            let Some(Some(workbench)) = window.root::<Workbench>() else {
                return;
            };
            let Some(view) = view.upgrade() else {
                return;
            };
            let onboarding = ChatOnboarding::of(&workbench, cx);
            onboarding.update(cx, |onboarding, cx| onboarding.attach(view, window, cx));
        });
    })
    .detach();
}

impl ChatOnboarding {
    /// `workbench`'s chooser, made the first time.
    pub(crate) fn of(workbench: &Entity<Workbench>, cx: &mut App) -> Entity<ChatOnboarding> {
        let id = workbench.entity_id();
        if let Some(onboarding) = cx.default_global::<Onboardings>().0.get(&id) {
            return onboarding.clone();
        }
        let onboarding = cx.new(|cx| ChatOnboarding::new(workbench, cx));
        cx.default_global::<Onboardings>()
            .0
            .insert(id, onboarding.clone());
        cx.observe_release(workbench, move |_, cx| {
            cx.default_global::<Onboardings>().0.remove(&id);
        })
        .detach();
        onboarding
    }

    fn new(workbench: &Entity<Workbench>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.subscribe(workbench, |this, _, _: &RootChanged, cx| this.refresh(cx)),
            cx.subscribe(workbench, |this, _, _: &TrustChanged, cx| this.refresh(cx)),
            cx.observe_global::<kiln::GlobalSettings<fe_config::Settings>>(|this, cx| {
                this.settings_changed(cx)
            }),
        ];
        ChatOnboarding {
            workbench: workbench.downgrade(),
            views: Vec::new(),
            found: None,
            checked: None,
            checks: 0,
            task: None,
            place: None,
            carry: false,
            resume: None,
            panel: None,
            _subscriptions: subscriptions,
        }
    }

    /// Follows `view`: its chooser's rows from now on, and what's chosen.
    fn attach(&mut self, view: Entity<ChatView>, window: &mut Window, cx: &mut Context<Self>) {
        let events = cx.subscribe_in(&view, window, |this, _, event: &SetupEvent, window, cx| {
            this.setup_event(event, window, cx)
        });
        let steps = [
            cx.subscribe_in(&view, window, |this, _, event: &StepEvent, window, cx| {
                this.step_event(event, window, cx)
            }),
            cx.observe(&view, |this, view, cx| {
                this.view_changed(&view, cx);
                chat_setup::show_block_step(&view, cx);
            }),
        ];
        self.views.push(Followed {
            view: view.downgrade(),
            _events: events,
            _steps: steps,
            wanted: false,
            asked: false,
        });
        // The restored chat, replacing the one the chooser was asked in.
        if self.carry && !view.read(cx).conversation().turns.is_empty() {
            self.carry = false;
            view.update(cx, |view, cx| view.ask_setup(cx));
        }
        // The resumed chat's transcript, replacing the one shown while its
        // session loaded.
        if let Some(epoch) = self.resume
            && let Some(panel) = self.panel(cx)
        {
            let (shown, now, resuming) = panel.read_with(cx, |panel, _| {
                (
                    panel.shown_view(),
                    panel.agent_epoch(),
                    panel.resuming_epoch(),
                )
            });
            if now != Some(epoch) {
                self.resume = None;
            } else if resuming.is_none() && shown.entity_id() == view.entity_id() {
                self.resume = None;
                view.update(cx, |view, cx| view.ask_setup(cx));
            }
        }
        self.refresh(cx);
    }

    /// Shows the chooser in `view` whether or not it can send, checking
    /// Claude Agent afresh; `restoring` if the panel may yet replace the
    /// view with the folder's last chat, and `resuming` the epoch of the
    /// Claude Agent chat still loading its session, whose transcript will.
    pub(crate) fn ask(
        &mut self,
        view: &Entity<ChatView>,
        restoring: bool,
        resuming: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        // A chat resuming is one History opened: no restore replaces it.
        self.carry = restoring && resuming.is_none();
        self.resume = resuming;
        for followed in &mut self.views {
            if followed.view.entity_id() == view.entity_id() {
                // As an opening: the preflight runs again.
                followed.wanted = false;
            }
        }
        view.update(cx, |view, cx| view.ask_setup(cx));
        self.refresh(cx);
    }

    /// A chooser asked for was closed, or a row chosen: the view's chooser
    /// goes back to what its own state calls for.
    fn view_changed(&mut self, view: &Entity<ChatView>, cx: &mut Context<Self>) {
        let closed = !view.read(cx).setup_asked()
            && self
                .views
                .iter()
                .any(|followed| followed.asked && followed.view.entity_id() == view.entity_id());
        if closed {
            self.carry = false;
            self.resume = None;
            self.refresh(cx);
        }
    }

    /// The window's Chat panel, followed from the first time it's seen.
    fn panel(&mut self, cx: &mut Context<Self>) -> Option<Entity<crate::ChatPanel>> {
        let workbench = self.workbench.upgrade()?;
        let panel = workbench.read(cx).dock().read(cx).chat().cloned()?;
        if self.panel.as_ref().map(|(id, _)| *id) != Some(panel.entity_id()) {
            let changes = cx.observe(&panel, |this, _, cx| this.refresh(cx));
            self.panel = Some((panel.entity_id(), changes));
        }
        Some(panel)
    }

    /// Whether the window's folder offers Claude Agent, and if not why.
    fn place(&self, cx: &App) -> Place {
        let Some(workbench) = self.workbench.upgrade() else {
            return Place::NotGit;
        };
        let workbench = workbench.read(cx);
        if !workbench.root_trusted() {
            return Place::Untrusted;
        }
        let Some(root) = workbench.root() else {
            return Place::NotGit;
        };
        // As the panel's own Agent choice looks (a few stats).
        if in_git_repository(root) {
            Place::Offered
        } else {
            Place::NotGit
        }
    }

    /// Sets each view's chooser from things as they are now, running the
    /// preflight afresh if a chooser opened, or the folder came to offer
    /// Claude Agent, while a view wants one.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.views
            .retain(|followed| followed.view.upgrade().is_some());
        let place = self.place(cx);
        let came = self.place.replace(place) != Some(place);
        let mut views = Vec::new();
        let (mut wanted, mut opened) = (false, false);
        for followed in &mut self.views {
            let Some(view) = followed.view.upgrade() else {
                continue;
            };
            followed.asked = view.read(cx).setup_asked();
            let wants = followed.asked || view.read(cx).setup_wanted();
            opened |= wants && !followed.wanted;
            wanted |= wants;
            followed.wanted = wants;
            views.push(view);
        }
        if wanted && place == Place::Offered && (opened || came) {
            self.run_check(cx);
        }
        let has_key =
            (self.workbench.upgrade()).is_some_and(|workbench| has_key(workbench.read(cx), cx));
        // Followed for its key from now on.
        self.panel(cx);
        let agent = self.agent_row(place);
        let setup = ChatSetup {
            heading: tr!("workbench-chat-setup-heading"),
            hint: tr!("workbench-chat-setup-hint"),
            rows: vec![agent.clone(), api_row(has_key)],
            settings_link: true,
        };
        // An empty Claude Agent chat shows it until its agent is known to
        // send: while the check for its opening, or for changed settings,
        // is under way too, whatever an earlier one found.
        let agent_cant = !matches!(agent.state, SetupState::Ready(_));
        // In its place, while the last check found something to set up, the
        // steps to take: still shown while Retry checks again.
        let steps = (self.found.as_ref())
            .filter(|_| place == Place::Offered)
            .and_then(|found| chat_setup::steps(found, self.task.is_some()));
        for view in views {
            let hosted = view.read(cx).is_hosted();
            let asked = view.read(cx).setup_asked();
            let setup = (asked || !hosted || agent_cant).then(|| setup.clone());
            let steps = steps.clone().filter(|_| hosted);
            view.update(cx, |view, cx| {
                view.set_setup(setup, cx);
                view.set_setup_steps(steps, cx);
            });
        }
    }

    /// The Claude Agent row, where things are.
    fn agent_row(&self, place: Place) -> SetupRow {
        let state = match (place, &self.found) {
            (Place::Untrusted, _) => {
                SetupState::Unavailable(tr!("workbench-chat-setup-agent-untrusted"))
            }
            (Place::NotGit, _) => SetupState::Unavailable(tr!("workbench-chat-agent-not-git")),
            (Place::Offered, _) if self.task.is_some() => SetupState::Checking,
            (Place::Offered, None) => SetupState::Checking,
            (Place::Offered, Some(found)) => preflight_state(found),
        };
        let action = match state {
            // Choosing one that needs setup opens a Claude Agent chat, which
            // shows the guided setup (T840).
            SetupState::Ready(_) | SetupState::NeedsSetup(_) => SetupAction::Choose,
            SetupState::Checking | SetupState::Unavailable(_) => SetupAction::None,
        };
        SetupRow {
            id: AGENT_ROW.into(),
            title: tr!("workbench-chat-agent-claude"),
            detail: tr!("workbench-chat-setup-agent-detail"),
            state,
            action,
        }
    }

    /// Starts the preflight with the settings now; its answer replaces any
    /// earlier one's, and one under way is dropped.
    fn run_check(&mut self, cx: &mut Context<Self>) {
        let settings = agent_settings(cx).claude_code;
        let runner = PreflightRunner::of(cx);
        self.checks += 1;
        let check = self.checks;
        self.checked = Some(settings.clone());
        let found = (runner.0)(settings, cx);
        self.task = Some(cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                if this.checks == check {
                    this.found = Some(found);
                    this.task = None;
                    this.refresh(cx);
                }
            })
            .ok();
        }));
    }

    /// `agents.claude_code` changed since the preflight ran: run it again,
    /// if the folder offers Claude Agent (T839 review F4). Elsewhere the
    /// check waits for the folder to offer it while a chooser wants one
    /// ([`ChatOnboarding::refresh`]), or for the next chooser's opening.
    fn settings_changed(&mut self, cx: &mut Context<Self>) {
        let Some(checked) = &self.checked else {
            return;
        };
        if *checked != agent_settings(cx).claude_code && self.place(cx) == Place::Offered {
            self.run_check(cx);
            self.refresh(cx);
        }
    }

    fn setup_event(&mut self, event: &SetupEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SetupEvent::Chosen(id) => {
                let kind = match id.as_ref() {
                    AGENT_ROW => ChatKind::Acp,
                    API_ROW => ChatKind::Api,
                    _ => return,
                };
                let Some(panel) = self.panel(cx) else {
                    return;
                };
                // The view that chose is replaced: once its event is out.
                window.defer(cx, move |window, cx| {
                    panel.update(cx, |panel, cx| panel.choose_agent(kind, window, cx));
                });
            }
            SetupEvent::Retry(id) => {
                if id.as_ref() == AGENT_ROW {
                    self.recheck(cx);
                }
            }
            SetupEvent::OpenSettings => {
                let Some(workbench) = self.workbench.upgrade() else {
                    return;
                };
                window.defer(cx, move |window, cx| {
                    workbench.update(cx, |workbench, cx| workbench.open_settings_ui(window, cx));
                });
            }
        }
    }

    /// Checks Claude Agent's programs again, if the folder offers it: Check
    /// Again, and the guided setup's Retry.
    pub(crate) fn recheck(&mut self, cx: &mut Context<Self>) {
        if self.place(cx) == Place::Offered {
            self.run_check(cx);
            self.refresh(cx);
        }
    }

    /// A guided setup's button: Retry checks again; the rest are its
    /// actions ([`chat_setup::act`]), each Open Terminal typing into its
    /// own session.
    fn step_event(&mut self, event: &StepEvent, window: &mut Window, cx: &mut Context<Self>) {
        if *event == StepEvent::Retry {
            return self.recheck(cx);
        }
        let Some(workbench) = self.workbench.upgrade() else {
            return;
        };
        let event = event.clone();
        // The view is mid-event and the workbench may be mid-update: after.
        window.defer(cx, move |window, cx| {
            chat_setup::act(&event, &workbench, window, cx)
        });
    }

    /// What the last preflight to finish found.
    #[cfg(test)]
    pub(crate) fn preflight(&self) -> Option<&Preflight> {
        self.found.as_ref()
    }
}

/// The API key row: ready with a key, else its button asks for one.
fn api_row(has_key: bool) -> SetupRow {
    let (state, action) = if has_key {
        (SetupState::Ready(None), SetupAction::Choose)
    } else {
        (
            SetupState::NeedsSetup(tr!("workbench-chat-setup-api-no-key")),
            SetupAction::SetKey,
        )
    };
    SetupRow {
        id: API_ROW.into(),
        title: tr!("workbench-chat-agent-api"),
        detail: tr!("workbench-chat-setup-api-detail"),
        state,
        action,
    }
}

/// The Claude Agent row's state from what the preflight found: ready with
/// the versions, or the first thing missing or too old.
fn preflight_state(found: &Preflight) -> SetupState {
    match (&found.claude, &found.adapter) {
        (Report::Missing { configured: true }, _) => {
            SetupState::NeedsSetup(tr!("workbench-chat-setup-claude-configured"))
        }
        (Report::Missing { configured: false }, _) => {
            SetupState::NeedsSetup(tr!("workbench-chat-agent-claude-missing"))
        }
        (_, Report::Missing { configured: true }) => {
            SetupState::NeedsSetup(tr!("workbench-chat-setup-adapter-configured"))
        }
        (_, Report::Missing { configured: false }) => {
            SetupState::NeedsSetup(tr!("workbench-chat-agent-adapter-missing"))
        }
        (_, Report::TooOld { version, floor, .. }) => SetupState::NeedsSetup(tr!(
            "workbench-chat-setup-adapter-too-old",
            version = dotted(*version),
            floor = dotted(*floor)
        )),
        (claude, Report::Found { version, .. }) => {
            let claude = match claude {
                Report::Found { version, .. } => *version,
                Report::TooOld { version, .. } => Some(*version),
                Report::Missing { .. } => None,
            };
            SetupState::Ready(Some(tr!(
                "workbench-chat-setup-agent-ready",
                claude = shown_version(claude),
                adapter = shown_version(*version)
            )))
        }
    }
}

pub(crate) fn dotted((major, minor, patch): Version) -> String {
    format!("{major}.{minor}.{patch}")
}

/// A version as the ready row shows it: dotted, or that it's unknown.
pub(crate) fn shown_version(version: Option<Version>) -> SharedString {
    match version {
        Some(version) => dotted(version).into(),
        None => tr!("workbench-chat-setup-version-unknown"),
    }
}

#[cfg(test)]
#[path = "chat_onboarding_tests.rs"]
pub(crate) mod tests;
