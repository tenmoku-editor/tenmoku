//! The chat's chooser in a headless window: the rows' state from a fake
//! preflight ([`PreflightRunner`] on a [`FakeHost`], no real `claude`), the
//! folder's trust and git, and the key; choosing a row sets the header's
//! Agent choice. A Claude Agent chat whose check found something missing
//! shows the guided setup instead ([`crate::chat_setup`], whose tests share
//! these helpers).
//! The folders are temporary, with `.txt` files only, so no language
//! server starts.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    sync::Arc,
};

use fe_acp::preflight::{Preflight, Report};
use fe_chat::{ChatKind, ChatProvider, ScriptedProvider};
use fe_chat_view::{ChatView, SendMessage, SetupAction, SetupState};
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use futures::channel::oneshot;
use gpui::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::secrets::MemoryStore;

use super::{AGENT_ROW, API_ROW, ChatOnboarding, PreflightRunner, found, preflight_state};
use crate::{
    ChatPanel, Workbench,
    chat_panel::KeySource,
    settings_editor::SettingsEditor,
    tests::{committed_repo, open_root, settings_file},
};

/// The machine the fake preflight looks at.
pub(crate) struct FakeHost {
    /// How many times the preflight ran.
    runs: Cell<usize>,
    /// Whether `claude` is installed.
    pub(crate) claude: Cell<bool>,
    /// Whether the adapter is installed (unless the settings name an old
    /// one).
    pub(crate) adapter: Cell<bool>,
    /// While set, each check waits for [`FakeHost::release`].
    pub(crate) hold: Cell<bool>,
    held: RefCell<Vec<oneshot::Sender<()>>>,
}

impl FakeHost {
    pub(crate) fn runs(&self) -> usize {
        self.runs.get()
    }

    /// Lets the checks held so far answer.
    pub(crate) fn release(&self, cx: &mut VisualTestContext) {
        for held in self.held.borrow_mut().drain(..) {
            held.send(()).ok();
        }
        draw(cx);
    }
}

/// A fake preflight on a [`FakeHost`] with `claude` and the adapter
/// installed: the adapter too old at `/old/adapter`, else both found with
/// versions.
pub(crate) fn fake_preflight(cx: &mut TestAppContext) -> Rc<FakeHost> {
    let host = Rc::new(FakeHost {
        runs: Cell::new(0),
        claude: Cell::new(true),
        adapter: Cell::new(true),
        hold: Cell::new(false),
        held: RefCell::new(Vec::new()),
    });
    let machine = host.clone();
    cx.update(|cx| {
        cx.set_global(PreflightRunner(Rc::new(move |settings, cx| {
            machine.runs.set(machine.runs.get() + 1);
            let adapter = if settings.adapter == "/old/adapter" {
                Report::TooOld {
                    path: "/old/adapter".into(),
                    version: (0, 90, 0),
                    floor: (0, 106, 0),
                }
            } else if machine.adapter.get() {
                found(Some((0, 106, 1)))
            } else {
                Report::Missing { configured: false }
            };
            let claude = if machine.claude.get() {
                found(Some((2, 1, 3)))
            } else {
                Report::Missing { configured: false }
            };
            let answer = Preflight { claude, adapter };
            if !machine.hold.get() {
                return gpui::Task::ready(answer);
            }
            let (release, held) = oneshot::channel();
            machine.held.borrow_mut().push(release);
            cx.background_spawn(async move {
                held.await.ok();
                answer
            })
        })));
    });
    host
}

/// A workbench on `root`, trusted or not, its chat with no key (a
/// `MemoryStore` keychain) and scripted providers, and the Chat panel
/// open.
pub(crate) fn open_chat<'a>(
    root: &Path,
    trusted: bool,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workbench>,
    Entity<ChatPanel>,
    &'a mut VisualTestContext,
) {
    cx.update(|cx| {
        cx.set_global(KeySource {
            env: None,
            store: Arc::new(MemoryStore::new()),
        });
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(|_, _| Arc::new(ScriptedProvider::new([])) as Arc<dyn ChatProvider>),
        );
    });
    let (workbench, cx) = open_root(cx, root);
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(trusted, cx));
    draw(cx);
    let stack = ContextStack::new().with(ContextFrame::new(crate::KEY_CONTEXT));
    let run = RunCommand(Invocation::of("chat.open").unwrap().context(stack));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
    let panel = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).chat().cloned().expect("made")
    });
    (workbench, panel, cx)
}

pub(crate) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

pub(crate) fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = (cx.debug_bounds(selector)).unwrap_or_else(|| panic!("{selector} drawn"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

pub(crate) fn view(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> Entity<ChatView> {
    panel.read_with(cx, |panel, _| panel.view().clone())
}

/// The shown chat's chooser row `id`: its state and action, if the
/// chooser shows.
pub(crate) fn row(
    panel: &Entity<ChatPanel>,
    id: &str,
    cx: &mut VisualTestContext,
) -> Option<(SetupState, SetupAction)> {
    let view = view(panel, cx);
    view.read_with(cx, |view, _| {
        if !view.setup_shown() {
            return None;
        }
        let row = view.setup()?.rows.iter().find(|row| row.id == id)?;
        Some((row.state.clone(), row.live_action()))
    })
}

pub(crate) fn state_text(state: &SetupState) -> String {
    match state {
        SetupState::Ready(text) => text.as_ref().map(ToString::to_string).unwrap_or_default(),
        SetupState::NeedsSetup(text) | SetupState::Unavailable(text) => text.to_string(),
        SetupState::Checking => String::new(),
    }
}

/// Rewrites the settings file and has the app read it.
fn rewrite(
    path: &Path,
    sender: &kiln::platform::config::BatchSender,
    text: &str,
    cx: &mut VisualTestContext,
) {
    std::fs::write(path, text).unwrap();
    sender.send(vec![path.to_owned()]);
    draw(cx);
}

#[gpui::test]
fn chooser_shows_preflight_state(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);

    // No key: the chooser stands in the empty chat, the Claude Agent row
    // with the versions the preflight found, run once.
    assert!(cx.debug_bounds("chat-no-key").is_some());
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert_eq!(state_text(&state), "Claude Code 2.1.3, adapter 0.106.1");
    assert!(matches!(state, SetupState::Ready(_)));
    assert_eq!(action, SetupAction::Choose);
    assert!(cx.debug_bounds("chat-setup-choose-claude-agent").is_some());
    assert_eq!(host.runs(), 1);
    let ran = cx.update(|_, cx| {
        ChatOnboarding::of(&workbench, cx)
            .read(cx)
            .preflight()
            .cloned()
    });
    assert!(ran.is_some_and(|found| found.ready()));

    // The settings link opens the Settings tab.
    click("chat-setup-settings", cx);
    let settings = workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter()).any(|pane| {
            (pane.read(cx).tabs().iter())
                .any(|tab| tab.item().downcast_ref::<SettingsEditor>().is_some())
        })
    });
    assert!(settings, "a Settings tab");

    // What the row says for each other answer.
    let missing = |configured| Report::Missing { configured };
    let cases = [
        (missing(false), found(None), "`claude` wasn't found"),
        (missing(true), found(None), "agents.claude_code.claude"),
        (found(None), missing(false), "needs the ACP adapter"),
        (found(None), missing(true), "agents.claude_code.adapter"),
        (
            found(None),
            Report::TooOld {
                path: "/a".into(),
                version: (0, 90, 0),
                floor: (0, 106, 0),
            },
            "is 0.90.0: update it to 0.106.0",
        ),
        (found(None), found(None), "Claude Code version unknown"),
    ];
    for (claude, adapter, says) in cases {
        let state = preflight_state(&Preflight { claude, adapter });
        assert!(state_text(&state).contains(says), "{state:?} says {says}");
    }
}

#[gpui::test]
fn choosing_claude_agent_sets_the_header_choice(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Api
    );

    click("chat-setup-choose-claude-agent", cx);
    // A Claude Agent chat, which can send: no chooser over it.
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Acp
    );
    assert!(view(&panel, cx).read_with(cx, |view, _| view.is_hosted()));
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!view(&panel, cx).read_with(cx, |view, cx| view.composer().read(cx).is_read_only()));

    // New chats keep it, as the header's choice does.
    click("chat-new", cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Acp
    );
}

#[gpui::test]
fn api_key_row_without_key_asks_for_one(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);

    let (state, action) = row(&panel, API_ROW, cx).expect("the API key row");
    assert_eq!(state_text(&state), "No API key yet");
    assert_eq!(action, SetupAction::SetKey);
    assert!(view(&panel, cx).read_with(cx, |view, cx| view.composer().read(cx).is_read_only()));

    // Its button is the Set API Key flow: the key form, then the chat can
    // send and the chooser goes.
    click("chat-set-key", cx);
    assert!(cx.debug_bounds("chat-key-form").is_some());
    cx.simulate_input("sk-ant-test");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(cx.debug_bounds("chat-key-form").is_none());
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!view(&panel, cx).read_with(cx, |view, cx| view.composer().read(cx).is_read_only()));
    // Ready now, were it shown.
    let view = view(&panel, cx);
    let api = view.read_with(cx, |view, _| {
        let setup = view.setup().expect("set");
        let row = setup.rows.iter().find(|row| row.id == API_ROW).unwrap();
        (row.state.clone(), row.live_action())
    });
    assert_eq!(api, (SetupState::Ready(None), SetupAction::Choose));
}

#[gpui::test]
fn untrusted_or_non_git_folder_disables_claude_agent(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    let (workbench, panel, cx) = open_chat(root.path(), false, cx);

    // Untrusted: why, and no button; nor did the preflight run.
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert_eq!(
        state,
        SetupState::Unavailable("Claude Agent works only in a trusted folder.".into())
    );
    assert_eq!(action, SetupAction::None);
    assert!(cx.debug_bounds("chat-setup-row-claude-agent").is_some());
    assert!(cx.debug_bounds("chat-setup-choose-claude-agent").is_none());
    assert_eq!(host.runs(), 0);
    // Nor does pressing it as a button would change the chat's agent.
    view(&panel, cx).update(cx, |view, cx| view.press_setup_row(0, cx));
    draw(cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.agent_kind()),
        ChatKind::Api
    );

    // Trusted, but not a git repository.
    std::fs::remove_dir_all(root.path().join(".git")).unwrap();
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert!(
        state_text(&state).contains("isn't a git repository"),
        "{state:?}"
    );
    assert!(matches!(state, SetupState::Unavailable(_)));
    assert_eq!(action, SetupAction::None);
    assert!(cx.debug_bounds("chat-setup-choose-claude-agent").is_none());
    assert_eq!(host.runs(), 0);
}

#[gpui::test]
fn agent_settings_change_reruns_preflight(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let config = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    let (path, sender) = settings_file(config.path(), "", cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    assert_eq!(host.runs(), 1);
    // Its new chat checks again, as each chooser's opening does.
    click("chat-setup-choose-claude-agent", cx);
    assert_eq!(host.runs(), 2);
    assert!(cx.debug_bounds("chat-no-key").is_none());

    // The adapter set to an old one: checked again, and the Claude Agent
    // chat, which can't send now, shows the guided setup in the chooser's
    // place (T840).
    rewrite(
        &path,
        &sender,
        "[agents.claude_code]\nadapter = \"/old/adapter\"\n",
        cx,
    );
    assert_eq!(host.runs(), 3);
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the chooser over the agent's chat");
    assert!(state_text(&state).contains("0.90.0"), "{state:?}");
    assert_eq!(action, SetupAction::Choose);
    assert!(steps_shown(cx));
    try_send(&view(&panel, cx), "hello", cx);
    assert!(refused(&view(&panel, cx), "hello", cx));

    // Other settings don't check again.
    rewrite(
        &path,
        &sender,
        "[agents.claude_code]\nadapter = \"/old/adapter\"\n[agents.permissions]\nread = \"ask\"\n",
        cx,
    );
    assert_eq!(host.runs(), 3);

    // Back: ready, and the chat can send again.
    rewrite(&path, &sender, "", cx);
    assert_eq!(host.runs(), 4);
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!steps_shown(cx));
    assert!(!read_only(&view(&panel, cx), cx));
}

/// T839 review F4: a settings change checks nothing where Claude Agent
/// isn't offered; the folder offering it again checks the settings as
/// they are then.
#[gpui::test]
fn agent_settings_change_checks_nothing_where_claude_agent_is_not_offered(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let config = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    let (path, sender) = settings_file(config.path(), "", cx);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    assert_eq!(host.runs(), 1);

    // Untrusted, then the adapter setting changed: no check.
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
    draw(cx);
    let old = "[agents.claude_code]\nadapter = \"/old/adapter\"\n";
    rewrite(&path, &sender, old, cx);
    assert_eq!(host.runs(), 1);
    // Nor Check Again, pressed as its button would be.
    let onboarding = cx.update(|_, cx| ChatOnboarding::of(&workbench, cx));
    onboarding.update(cx, |onboarding, cx| onboarding.recheck(cx));
    draw(cx);
    assert_eq!(host.runs(), 1);

    // Trusted again, with the chooser up: checked, with the new settings.
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    assert_eq!(host.runs(), 2);
    let (state, _) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert!(state_text(&state).contains("0.90.0"), "{state:?}");

    // Not a git repository: a change checks nothing either.
    std::fs::remove_dir_all(root.path().join(".git")).unwrap();
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    let runs = host.runs();
    rewrite(&path, &sender, "", cx);
    assert_eq!(host.runs(), runs);
}

#[gpui::test]
fn installing_or_removing_a_program_shows_in_the_next_chooser(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (_, panel, cx) = open_chat(root.path(), true, cx);

    // No `claude`: why, and the button that opens its guided setup.
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert!(
        state_text(&state).contains("`claude` wasn't found"),
        "{state:?}"
    );
    assert_eq!(action, SetupAction::Choose);
    assert!(cx.debug_bounds("chat-setup-choose-claude-agent").is_some());
    assert_eq!(host.runs(), 1);

    // Installed: the next chooser, a new chat's, checks again and finds it.
    host.claude.set(true);
    click("chat-new", cx);
    assert_eq!(host.runs(), 2);
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the Claude Agent row");
    assert_eq!(state_text(&state), "Claude Code 2.1.3, adapter 0.106.1");
    assert_eq!(action, SetupAction::Choose);

    // Removed after that: choosing it checks again, and the Claude Agent
    // chat shows its guided setup.
    host.claude.set(false);
    click("chat-setup-choose-claude-agent", cx);
    assert_eq!(host.runs(), 3);
    assert!(view(&panel, cx).read_with(cx, |view, _| view.is_hosted()));
    let (state, _) = row(&panel, AGENT_ROW, cx).expect("the chooser over the agent's chat");
    assert!(
        state_text(&state).contains("`claude` wasn't found"),
        "{state:?}"
    );
    assert!(steps_shown(cx));

    // Installed again: its Retry finds it, and the chat can send.
    host.claude.set(true);
    click("chat-setup-steps-retry", cx);
    assert_eq!(host.runs(), 4);
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!steps_shown(cx));
    assert!(!read_only(&view(&panel, cx), cx));
}

#[gpui::test]
fn no_send_while_rechecking_after_a_failure(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let config = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    let (path, sender) = settings_file(config.path(), "", cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    click("chat-setup-choose-claude-agent", cx);
    let old = "[agents.claude_code]\nadapter = \"/old/adapter\"\n";
    rewrite(&path, &sender, old, cx);
    assert!(steps_shown(cx));

    // The settings fixed, the check held: the guided setup stays, its
    // Retry checking; a send sends nothing, and what was typed stays.
    host.hold.set(true);
    rewrite(&path, &sender, "", cx);
    assert_eq!(host.runs(), 4);
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the chooser while checking");
    assert_eq!((state, action), (SetupState::Checking, SetupAction::None));
    assert!(steps_shown(cx));
    let view = view(&panel, cx);
    assert!(view.read_with(cx, |view, _| view.setup_steps().unwrap().checking));
    try_send(&view, "hello", cx);
    assert!(refused(&view, "hello", cx));

    // Its answer: ready, and the chat opens, the text still there.
    host.release(cx);
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!steps_shown(cx));
    assert!(!read_only(&view, cx));
    assert!(refused(&view, "hello", cx));
}

/// Tries to send `text` from `view`'s composer, focused.
pub(crate) fn try_send(view: &Entity<ChatView>, text: &str, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| view.set_composer_text(text, cx));
    cx.update(|window, cx| {
        let composer = view.read(cx).composer().focus_handle(cx);
        window.focus(&composer, cx);
        window.dispatch_action(Box::new(SendMessage), cx);
    });
    draw(cx);
}

/// Whether `view` holds no turn and still `text`: nothing was sent.
pub(crate) fn refused(view: &Entity<ChatView>, text: &str, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, cx| {
        view.conversation().turns.is_empty() && view.composer_text(cx) == text
    })
}

/// Whether `view`'s composer is read-only.
pub(crate) fn read_only(view: &Entity<ChatView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, cx| view.composer().read(cx).is_read_only())
}

/// Whether the guided setup shows.
pub(crate) fn steps_shown(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("chat-setup-steps").is_some()
}

#[gpui::test]
fn no_send_while_rechecking_after_a_success(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let config = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    let (path, sender) = settings_file(config.path(), "", cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    // A Claude Agent chat its check found could send: open.
    click("chat-setup-choose-claude-agent", cx);
    assert_eq!(host.runs(), 2);
    assert!(cx.debug_bounds("chat-no-key").is_none());
    let chat = view(&panel, cx);
    assert!(!chat.read_with(cx, |view, cx| view.composer().read(cx).is_read_only()));

    // `claude` removed, and a new chat opened: its check held. Locked
    // while it runs, whatever the last one found; a send is refused.
    host.claude.set(false);
    host.hold.set(true);
    click("chat-new", cx);
    assert_eq!(host.runs(), 3);
    let chat = view(&panel, cx);
    assert!(chat.read_with(cx, |view, _| view.is_hosted()));
    let (state, action) = row(&panel, AGENT_ROW, cx).expect("the chooser while checking");
    assert_eq!((state, action), (SetupState::Checking, SetupAction::None));
    assert!(!steps_shown(cx));
    assert!(read_only(&chat, cx));
    try_send(&chat, "hello", cx);
    assert!(refused(&chat, "hello", cx));
    // Its answer: the failure, still nothing sent, in the guided setup.
    host.release(cx);
    let (state, _) = row(&panel, AGENT_ROW, cx).expect("the chooser over the agent's chat");
    assert!(
        state_text(&state).contains("`claude` wasn't found"),
        "{state:?}"
    );
    assert!(steps_shown(cx));
    try_send(&chat, "hello", cx);
    assert!(refused(&chat, "hello", cx));

    // Back, and found by Retry: open. Then a settings change, held:
    // locked again until its answer, the adapter too old.
    host.claude.set(true);
    host.hold.set(false);
    click("chat-setup-steps-retry", cx);
    assert!(cx.debug_bounds("chat-no-key").is_none());
    assert!(!steps_shown(cx));
    host.hold.set(true);
    let old = "[agents.claude_code]\nadapter = \"/old/adapter\"\n";
    rewrite(&path, &sender, old, cx);
    assert_eq!(host.runs(), 5);
    let (state, _) = row(&panel, AGENT_ROW, cx).expect("the chooser while checking");
    assert_eq!(state, SetupState::Checking);
    assert!(read_only(&chat, cx));
    try_send(&chat, "again", cx);
    assert!(refused(&chat, "again", cx));
    host.release(cx);
    let (state, _) = row(&panel, AGENT_ROW, cx).expect("the chooser over the agent's chat");
    assert!(state_text(&state).contains("0.90.0"), "{state:?}");
    assert!(steps_shown(cx));
    assert!(refused(&chat, "again", cx));
}
