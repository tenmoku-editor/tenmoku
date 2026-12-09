//! Claude Agent chats in the Chat panel (AG12, T1793): the header's Agent
//! choice, sends routed to the window's [`AcpHost`] and their updates
//! rendered, the § 4 states in place of the send, the first-open notice,
//! the picker driving the adapter's configuration options, and a saved
//! chat resumed with `session/load`.
//!
//! The adapter is the fake agent, in-process over `Channel::duplex()` as
//! fe-acp's own tests run it: no process, no network. Its turns run on a
//! thread of their own, so the tests let real time pass ([`until`]).
//!
//! [`AcpHost`]: crate::acp_host::AcpHost

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use fe_acp::claude_settings::Loosened;
use fe_acp::{
    AgentState, Channel,
    claude_settings::Environment,
    schema::{
        SessionConfigOption, SessionConfigOptionCategory, SessionConfigSelectOption, SessionMode,
        SessionModeState,
    },
};
use fe_chat::{ChatId, ChatProvider, ScriptedProvider};
use fe_chat_view::{ChatView, ChatViewEvent, PermissionAnswer, SendMessage, StopReply, ToolStatus};
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use futures::FutureExt as _;
use gpui::{Entity, Focusable as _, Task, TestAppContext, VisualTestContext};
use kiln::core::secrets::MemoryStore;
use serde_json::{Value, json};

use crate::{
    Workbench,
    acp_host::{AcpHost, AcpHostEvent, AcpLauncher, Connection},
    agent_audit::{AuditLog, file_for, read_log},
    chat_panel::{ChatPanel, ChatStateDir, KeySource, chat_store_worker::WorkerHandle},
    lane_record::lane_record_tests::{self, setup},
    tests::{committed_repo, open_root, settings_file},
};

// acp_host_tests includes it too, privately, for its process tests.
#[allow(
    dead_code,
    unreachable_pub,
    clippy::duplicate_mod,
    reason = "the fake's binary-only parts and the scripts no test here plays; \
              acp_host_tests' include is private to it"
)]
#[path = "../../fe-acp/src/bin/fe-acp-fake-agent.rs"]
mod fake;

/// A test's folders: the repository, the lanes' state, the chats' state
/// directory and the fake's.
struct Dirs {
    root: tempfile::TempDir,
    lanes: tempfile::TempDir,
    state: tempfile::TempDir,
    fake: tempfile::TempDir,
}

fn dirs() -> Dirs {
    Dirs {
        root: committed_repo(&[("a.txt", "one\n")]),
        lanes: tempfile::tempdir().unwrap(),
        state: tempfile::tempdir().unwrap(),
        fake: tempfile::tempdir().unwrap(),
    }
}

/// No managed settings, and a user config dir of its own in `dir`: the
/// machine's Claude Code settings never decide a test.
fn environment(dir: &Path) -> Environment {
    let claude_config = dir.join("claude");
    std::fs::create_dir_all(&claude_config).unwrap();
    Environment {
        managed_dirs: Vec::new(),
        managed_preferences: Vec::new(),
        user_config_dir: Some(claude_config),
        uninspectable_platform: None,
    }
}

/// The fake adapter playing `script` (the fake's script, less its record),
/// each connection a fresh one; and the file it records in.
fn fake_launcher(dir: &Path, script: Value) -> (AcpLauncher, PathBuf) {
    let (launcher, record, _) = counted_launcher(dir, script);
    (launcher, record)
}

/// [`fake_launcher`], and how many times it connected.
fn counted_launcher(dir: &Path, mut script: Value) -> (AcpLauncher, PathBuf, Arc<AtomicUsize>) {
    let record = dir.join("record.jsonl");
    script["record"] = json!(record);
    let connects = Arc::new(AtomicUsize::new(0));
    let counted = connects.clone();
    let launcher = AcpLauncher {
        connect: Arc::new(move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            let script: fake::Script = serde_json::from_value(script.clone()).unwrap();
            let (client_end, agent_end) = Channel::duplex();
            let (client, incoming, connection) = fe_acp::connect(client_end);
            thread::spawn(move || async_io::block_on(fake::serve(agent_end, script)));
            Ok(Connection {
                client,
                incoming,
                connection: connection.boxed(),
                process: None,
            })
        }),
        environment: environment(dir),
        git: PathBuf::from("git"),
    };
    (launcher, record, connects)
}

/// An adapter that's refused with `state` before it starts.
fn refusing(dir: &Path, state: AgentState) -> AcpLauncher {
    AcpLauncher {
        connect: Arc::new(move |_, _| Err(state.clone())),
        environment: environment(dir),
        git: PathBuf::from("git"),
    }
}

/// What the fake recorded under `method`. A line still being written isn't
/// read.
fn recorded(record: &Path, method: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(record).unwrap_or_default();
    (text.lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["method"] == method)
        .map(|line| line["params"].clone())
        .collect()
}

/// Lets the windows', the lane record's and the chat store's work land.
fn settle(cx: &mut VisualTestContext) {
    loop {
        lane_record_tests::run(cx);
        let ran = cx.update(|_, cx| {
            let worker = cx.try_global::<WorkerHandle>();
            worker.map_or(0, |handle| handle.0.run_pending())
        });
        if ran == 0 {
            break;
        }
    }
}

fn draw(cx: &mut VisualTestContext) {
    settle(cx);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    settle(cx);
}

/// Runs the app, with real time passing for the adapter, until `done`.
fn until(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A workbench on `dirs.root`, trusted unless `trusted` is false, with
/// `launcher` as its Claude Agent, chats kept in `dirs.state`, an API key
/// with no replies, and the Chat panel open.
fn open_chat<'a>(
    dirs: &Dirs,
    launcher: AcpLauncher,
    trusted: bool,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Workbench>,
    Entity<ChatPanel>,
    &'a mut VisualTestContext,
) {
    // The adapter's thread wakes the app.
    cx.executor().allow_parking();
    setup(cx, dirs.lanes.path(), dirs.root.path());
    cx.update(|cx| {
        cx.set_global(launcher);
        cx.set_global(ChatStateDir(Some(dirs.state.path().to_owned())));
        cx.set_global(KeySource {
            env: Some("key".to_owned()),
            store: Arc::new(MemoryStore::new()),
        });
        let provider = Arc::new(ScriptedProvider::new([]));
        ChatPanel::set_provider_factory(
            cx,
            Rc::new(move |_, _| provider.clone() as Arc<dyn ChatProvider>),
        );
        if !trusted {
            kiln_shell::trust::decide(dirs.root.path(), false, cx);
        }
    });
    let (workbench, cx) = open_root(cx, dirs.root.path());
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

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} drawn"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

fn view(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> Entity<ChatView> {
    panel.read_with(cx, |panel, _| panel.view().clone())
}

fn agent_shown(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> bool {
    panel.read_with(cx, |panel, _| panel.agent_shown())
}

/// Types `text` in the composer and sends it.
fn send(panel: &Entity<ChatPanel>, text: &str, cx: &mut VisualTestContext) {
    let view = view(panel, cx);
    view.update(cx, |view, cx| view.set_composer_text(text, cx));
    cx.update(|window, cx| window.dispatch_action(Box::new(SendMessage), cx));
    draw(cx);
}

/// Whether the shown chat has `turns` turns, none streaming.
fn finished(panel: &Entity<ChatPanel>, turns: usize, cx: &mut VisualTestContext) -> bool {
    let view = view(panel, cx);
    view.read_with(cx, |view, _| {
        view.conversation().turns.len() == turns && !view.is_streaming()
    })
}

/// What shows in place of the send: its text and details.
fn blocked(
    panel: &Entity<ChatPanel>,
    cx: &mut VisualTestContext,
) -> Option<(String, Option<String>)> {
    let view = view(panel, cx);
    view.read_with(cx, |view, _| {
        (view.send_blocked()).map(|(text, details)| (text.to_owned(), details.map(str::to_owned)))
    })
}

fn composer(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> String {
    let view = view(panel, cx);
    view.read_with(cx, |view, cx| view.composer_text(cx))
}

/// The saved chats of kind "acp" in `state`, whatever their folder.
fn saved_agent_chats(state: &Path) -> Vec<Value> {
    let mut found = Vec::new();
    let mut dirs = vec![state.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "json")
                && let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(chat) = serde_json::from_str::<Value>(&text)
                && chat["kind"] == "acp"
            {
                found.push(chat);
            }
        }
    }
    found
}

/// The adapter's options: a model and an effort, and the modes, the
/// fourth of which the picker never offers.
fn options_script() -> Value {
    let model = SessionConfigOption::select(
        "model",
        "Model",
        "opus".to_owned(),
        vec![
            SessionConfigSelectOption::new("opus", "Opus"),
            SessionConfigSelectOption::new("sonnet", "Sonnet"),
        ],
    )
    .category(SessionConfigOptionCategory::Model);
    let effort = SessionConfigOption::select(
        "effort",
        "Effort",
        "high".to_owned(),
        vec![
            SessionConfigSelectOption::new("low", "Low"),
            SessionConfigSelectOption::new("high", "High"),
        ],
    )
    .category(SessionConfigOptionCategory::ThoughtLevel);
    let modes = SessionModeState::new(
        "default",
        vec![
            SessionMode::new("default", "Default"),
            SessionMode::new("acceptEdits", "Accept Edits"),
            SessionMode::new("plan", "Plan"),
            SessionMode::new("bypassPermissions", "Bypass Permissions"),
        ],
    );
    json!({
        "config_options": [model, effort],
        "modes": modes,
        "turns": [{ "updates": ["Done."] }, { "updates": ["Again."] }],
    })
}

#[gpui::test]
fn the_agent_choice_switches_an_empty_chat_and_new_chats_keep_the_last_used(
    cx: &mut TestAppContext,
) {
    let dirs = dirs();
    let (launcher, _) = fake_launcher(dirs.fake.path(), json!({}));
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    // An API chat first, as before.
    assert!(!agent_shown(&panel, cx));
    assert!(!view(&panel, cx).read_with(cx, |view, _| view.is_hosted()));

    // The choice makes the empty chat a Claude Agent one: a hosted view.
    click("chat-agent-choice", cx);
    assert!(agent_shown(&panel, cx));
    assert!(view(&panel, cx).read_with(cx, |view, _| view.is_hosted()));
    assert_eq!(
        panel.read_with(cx, |panel, cx| panel.picker_label(cx)),
        "Claude Agent"
    );

    // New chats start with the agent last used, either way.
    click("chat-new", cx);
    assert!(agent_shown(&panel, cx));
    click("chat-agent-choice", cx);
    assert!(!agent_shown(&panel, cx));
    click("chat-new", cx);
    assert!(!agent_shown(&panel, cx));
}

#[gpui::test]
fn claude_agent_is_offered_only_in_a_trusted_git_folder(cx: &mut TestAppContext) {
    let dirs = dirs();
    let (launcher, _) = fake_launcher(dirs.fake.path(), json!({}));
    let (workbench, panel, cx) = open_chat(&dirs, launcher, false, cx);

    // Untrusted: the choice does nothing.
    click("chat-agent-choice", cx);
    assert!(!agent_shown(&panel, cx));

    // Trusted, it's offered; an empty Claude Agent chat whose folder loses
    // its trust becomes an API one.
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    click("chat-agent-choice", cx);
    assert!(agent_shown(&panel, cx));
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
    draw(cx);
    assert!(!agent_shown(&panel, cx));

    // Not a git repository: not offered, trusted or not.
    let plain = tempfile::tempdir_in(dunce::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    std::fs::write(plain.path().join("notes.txt"), "plans\n").unwrap();
    cx.update(|window, cx| {
        kiln_shell::trust::decide(plain.path(), true, cx);
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(plain.path().to_owned(), window, cx)
        });
    });
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    click("chat-agent-choice", cx);
    assert!(!agent_shown(&panel, cx));
}

#[gpui::test]
fn a_send_goes_to_the_chats_session_and_its_updates_render_as_rows(cx: &mut TestAppContext) {
    let dirs = dirs();
    let updates = json!([
        {
            "sessionUpdate": "tool_call",
            "toolCallId": "read-1",
            "title": "Read a.txt",
            "kind": "read",
            "status": "in_progress",
        },
        {
            "sessionUpdate": "tool_call_update",
            "toolCallId": "read-1",
            "status": "completed",
        },
        {
            "sessionUpdate": "plan",
            "entries": [{ "content": "Read it", "priority": "medium", "status": "completed" }],
        },
        { "sessionUpdate": "session_info_update", "title": "Reading a.txt" },
    ]);
    let script = json!({
        "turns": [{ "updates": ["It says ", "one."], "session_updates": updates }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    click("chat-agent-choice", cx);
    send(&panel, "What's in a.txt?", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    // The prompt went to the chat's session, and nothing to the API.
    let prompts = recorded(&record, "session/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0]["sessionId"], "fake-session");
    assert!(
        prompts[0]["prompt"]
            .to_string()
            .contains("What's in a.txt?")
    );

    // The chunks are the reply; the tool call and the plan are rows.
    let view = view(&panel, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.conversation().turns[0].text(), "It says one.");
        let rows = view.tool_rows(0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "read-1");
        assert_eq!(rows[0].status, ToolStatus::Done);
        assert_eq!(view.plan(0).len(), 1);
    });

    // A chat once sent keeps its agent.
    click("chat-agent-choice", cx);
    assert!(agent_shown(&panel, cx));

    // Saved after the turn, as a kind "acp" record.
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let saved = saved_agent_chats(dirs.state.path());
    assert_eq!(saved.len(), 1);
    let chat = &saved[0]["acp"];
    assert_eq!(chat["session"], "fake-session");
    assert_eq!(chat["title"], "Reading a.txt");
    assert_eq!(chat["transcript"][0]["reply"], "It says one.");
    assert_eq!(chat["transcript"][0]["prompt"], "What's in a.txt?");
}

#[gpui::test]
fn a_refused_send_shows_the_state_in_place_of_the_send(cx: &mut TestAppContext) {
    let dirs = dirs();
    let launcher = refusing(dirs.fake.path(), AgentState::AdapterNotInstalled);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    click("chat-agent-choice", cx);
    send(&panel, "Hello", cx);
    until(cx, |cx| blocked(&panel, cx).is_some());
    let (text, _) = blocked(&panel, cx).unwrap();
    assert!(
        text.starts_with("Claude Agent needs the ACP adapter."),
        "{text}"
    );
    // The refused prompt is back in the composer, and Copy Command copies
    // the install command.
    assert_eq!(composer(&panel, cx), "Hello");
    click("chat-blocked-action-0", cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some("npm install -g @agentclientprotocol/claude-agent-acp")
    );

    // Retry starts the session again: still refused, the state that
    // refuses it now shows.
    let not_logged_in = refusing(dirs.fake.path(), AgentState::NotLoggedIn);
    cx.update(|_, cx| cx.set_global(not_logged_in));
    click("chat-blocked-action-1", cx);
    until(cx, |cx| !busy(&panel, cx));
    let (text, _) = blocked(&panel, cx).unwrap();
    assert!(text.starts_with("Claude Code isn't logged in."), "{text}");

    // Put right, Retry takes the state away, and the prompt goes.
    let (launcher, record) = fake_launcher(dirs.fake.path(), json!({}));
    cx.update(|_, cx| cx.set_global(launcher));
    click("chat-blocked-action-1", cx);
    until(cx, |cx| !busy(&panel, cx));
    assert_eq!(blocked(&panel, cx), None);
    send(&panel, "Hello", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(recorded(&record, "session/prompt").len(), 1);
}

fn busy(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> bool {
    panel.read_with(cx, |panel, _| panel.agent_busy())
}

/// The action buttons drawn in place of the send.
fn actions_drawn(cx: &mut VisualTestContext) -> usize {
    [
        "chat-blocked-action-0",
        "chat-blocked-action-1",
        "chat-blocked-action-2",
    ]
    .into_iter()
    .filter(|selector| cx.debug_bounds(selector).is_some())
    .count()
}

/// Review F9: every § 4 state shows in place of the send, with its
/// details and its buttons, and nothing is sent meanwhile.
#[gpui::test]
fn every_state_shows_in_place_of_the_send_with_its_details_and_actions(cx: &mut TestAppContext) {
    let dirs = dirs();
    let launcher = refusing(dirs.fake.path(), AgentState::AdapterNotInstalled);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    let loosened = Loosened::Unparsable {
        file: PathBuf::from("/claude/settings.json"),
        error: "expected value".to_owned(),
    };
    let install = "npm install -g @agentclientprotocol/claude-agent-acp";
    let cases = [
        (
            AgentState::AdapterNotInstalled,
            "Claude Agent needs the ACP adapter.",
            None,
            2,
            Some(install),
        ),
        (
            AgentState::ClaudeNotInstalled,
            "Claude Agent runs your installed Claude Code",
            None,
            0,
            None,
        ),
        (
            AgentState::NotLoggedIn,
            "Claude Code isn't logged in.",
            None,
            2,
            Some("claude /login"),
        ),
        (
            AgentState::AdapterTooOld {
                version: Some("0.90.0".to_owned()),
            },
            "Update the Claude Agent adapter to 0.106.0 or later.",
            Some("0.90.0"),
            0,
            None,
        ),
        (
            AgentState::SandboxUnavailable {
                details: "bwrap: not found".to_owned(),
            },
            "Claude Code's sandbox isn't available",
            Some("bwrap: not found"),
            0,
            None,
        ),
        (
            AgentState::SandboxLoosened(loosened.clone()),
            "A Claude Code settings file doesn't parse (`/claude/settings.json`: expected value)",
            None,
            1,
            None,
        ),
        (
            AgentState::NotAGitRepository,
            "Claude Agent works in a git worktree",
            None,
            0,
            None,
        ),
        (
            AgentState::Disconnected {
                stderr: vec!["adapter: boom".to_owned(), "exit 1".to_owned()],
            },
            "Claude Agent stopped.",
            Some("adapter: boom\nexit 1"),
            1,
            None,
        ),
        (
            AgentState::Failed {
                details: "no lane".to_owned(),
            },
            "Claude Agent couldn't go on.",
            Some("no lane"),
            1,
            None,
        ),
    ];
    for (state, text, details, actions, copies) in cases {
        cx.update(|_, cx| cx.set_global(refusing(dirs.fake.path(), state.clone())));
        click("chat-new", cx);
        send(&panel, "Hello", cx);
        until(cx, |cx| blocked(&panel, cx).is_some());
        let (shown, shown_details) = blocked(&panel, cx).unwrap();
        assert!(shown.starts_with(text), "{state:?}: {shown}");
        assert_eq!(shown_details.as_deref(), details, "{state:?}");
        assert_eq!(actions_drawn(cx), actions, "{state:?}");
        if let Some(command) = copies {
            click("chat-blocked-action-0", cx);
            let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
            assert_eq!(copied.as_deref(), Some(command), "{state:?}");
        }
        // The refused prompt is back in the composer, and doesn't go again.
        assert_eq!(composer(&panel, cx), "Hello", "{state:?}");
        cx.update(|window, cx| window.dispatch_action(Box::new(SendMessage), cx));
        draw(cx);
        assert_eq!(composer(&panel, cx), "Hello", "{state:?}");
        assert!(finished(&panel, 1, cx), "{state:?}");
    }
}

#[gpui::test]
fn the_claude_agent_notice_shows_until_dismissed_and_the_dismissal_is_kept(
    cx: &mut TestAppContext,
) {
    let dirs = dirs();
    let (launcher, _) = fake_launcher(dirs.fake.path(), json!({}));
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    // Not over an API chat.
    assert!(cx.debug_bounds("chat-agent-notice").is_none());
    click("chat-agent-choice", cx);
    assert!(panel.read_with(cx, |panel, _| panel.agent_notice_shown()));
    assert!(cx.debug_bounds("chat-agent-notice").is_some());

    click("chat-agent-notice-dismiss", cx);
    assert!(cx.debug_bounds("chat-agent-notice").is_none());
    until(cx, |_| {
        dirs.state.path().join("chats/agent-notice-seen").exists()
    });
    // A new Claude Agent chat doesn't show it again.
    click("chat-new", cx);
    assert!(agent_shown(&panel, cx));
    assert!(!panel.read_with(cx, |panel, _| panel.agent_notice_shown()));
}

#[gpui::test]
fn the_picker_lists_the_adapters_options_and_a_pick_sets_them(cx: &mut TestAppContext) {
    let dirs = dirs();
    let (launcher, record) = fake_launcher(dirs.fake.path(), options_script());
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let label =
        |cx: &mut VisualTestContext| panel.read_with(cx, |panel, cx| panel.picker_label(cx));
    let rows = |cx: &mut VisualTestContext| panel.read_with(cx, |panel, _| panel.agent_picker());

    click("chat-agent-choice", cx);
    send(&panel, "Go", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    // The session's options seed the header: the model and effort as the
    // adapter names them, and the three modes, never bypassPermissions.
    assert_eq!(label(cx), "Opus · High");
    let expected: Vec<(String, bool)> = [
        ("Opus", true),
        ("Sonnet", false),
        ("Low", false),
        ("High", true),
        ("Default", true),
        ("Accept Edits", false),
        ("Plan", false),
    ]
    .into_iter()
    .map(|(label, current)| (label.to_owned(), current))
    .collect();
    assert_eq!(rows(cx), expected);

    // A pick is sent as set_config_option, and the header follows.
    click("chat-model-picker", cx);
    assert!(cx.debug_bounds("chat-picker-list").is_some());
    click("chat-agent-row-1", cx);
    until(cx, |cx| label(cx) == "Sonnet · High");
    let set = recorded(&record, "session/set_config_option");
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["configId"], "model");
    assert_eq!(set[0]["value"], "sonnet");

    // A mode is sent as set_mode.
    click("chat-model-picker", cx);
    click("chat-agent-row-5", cx);
    until(cx, |cx| rows(cx)[5] == ("Accept Edits".to_owned(), true));
    let modes = recorded(&record, "session/set_mode");
    assert_eq!(modes.len(), 1);
    assert_eq!(modes[0]["modeId"], "acceptEdits");
}

#[gpui::test]
fn a_saved_agent_chat_reopens_at_once_then_resumes_with_session_load(cx: &mut TestAppContext) {
    let dirs = dirs();
    let replay = json!([
        { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Hi" } },
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hello, as replayed." } },
    ]);
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "replay": replay,
        "load_gate": gate,
        "turns": [{ "updates": ["Hello."] }, { "updates": ["Still here."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();

    // A new chat closes the session; History opens the saved one again.
    click("chat-new", cx);
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| panel.open_chat_from_history(id, window, cx))
    });
    draw(cx);
    assert_eq!(panel.read_with(cx, |panel, _| panel.agent_chat()), Some(id));
    let text = |cx: &mut VisualTestContext| {
        let view = view(&panel, cx);
        view.read_with(cx, |view, _| {
            (view.conversation().turns.iter())
                .map(|turn| turn.text())
                .collect::<Vec<_>>()
        })
    };
    // The saved transcript shows while the session loads, nothing sent
    // meanwhile; then the adapter's replay replaces it.
    until(cx, |_| recorded(&record, "session/load").len() == 1);
    assert_eq!(text(cx), ["Hello."]);
    assert_eq!(
        blocked(&panel, cx),
        Some(("Resuming the Claude Agent session…".to_owned(), None))
    );
    send(&panel, "Too soon", cx);
    assert_eq!(text(cx), ["Hello."]);
    assert_eq!(composer(&panel, cx), "Too soon");
    view(&panel, cx).update(cx, |view, cx| view.set_composer_text("", cx));
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none());
    let loads = recorded(&record, "session/load");
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0]["sessionId"], "fake-session");
    assert_eq!(text(cx), ["Hello, as replayed."]);

    // The next send goes on in the same session.
    send(&panel, "Still there?", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    let prompts = recorded(&record, "session/prompt");
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1]["sessionId"], "fake-session");
    assert_eq!(text(cx), ["Hello, as replayed.", "Still here."]);
}

/// T841 review F2: a chooser asked for while a saved Claude Agent chat's
/// session loads is in the view that replaces the transcript once it has.
#[gpui::test]
fn a_chooser_asked_while_a_chat_resumes_stays_when_it_has(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "replay": [
            { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Hi" } },
            { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Replayed." } },
        ],
        "load_gate": gate,
        "turns": [{ "updates": ["Hello."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    click("chat-new", cx);
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| panel.open_chat_from_history(id, window, cx))
    });
    until(cx, |_| recorded(&record, "session/load").len() == 1);
    assert!(blocked(&panel, cx).is_some(), "still resuming");

    // Set Up AI Chat… while it loads.
    let stack = ContextStack::new().with(ContextFrame::new(crate::KEY_CONTEXT));
    let run = RunCommand(Invocation::of("chat.setup").unwrap().context(stack));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
    let asked =
        |cx: &mut VisualTestContext| view(&panel, cx).read_with(cx, |view, _| view.setup_asked());
    assert!(asked(cx));
    let loading = view(&panel, cx);

    // The replay replaces the view, and the chooser goes with it.
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none());
    assert_ne!(view(&panel, cx), loading, "the transcript's own view");
    assert!(asked(cx));
    assert_eq!(
        view(&panel, cx).read_with(cx, |view, _| view.conversation().turns.len()),
        1
    );

    // Closing it goes back to the chat.
    view(&panel, cx).update(cx, |view, cx| view.close_setup(cx));
    draw(cx);
    assert!(!asked(cx));
}

#[gpui::test]
fn a_saved_agent_chat_whose_lane_is_gone_stays_read_only(cx: &mut TestAppContext) {
    let dirs = dirs();
    let script = json!({ "turns": [{ "updates": ["Hello."] }] });
    let (launcher, _) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);

    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    click("chat-new", cx);

    // Its lane, as the record has it, is no longer the chat's.
    for file in walk_json(dirs.state.path()) {
        let text = std::fs::read_to_string(&file).unwrap();
        let mut chat: Value = serde_json::from_str(&text).unwrap();
        if chat["kind"] == "acp" {
            chat["acp"]["lane"] = json!(99);
            std::fs::write(&file, chat.to_string()).unwrap();
        }
    }
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| panel.open_chat_from_history(id, window, cx))
    });
    until(cx, |cx| {
        blocked(&panel, cx).is_some_and(|(text, _)| text != "Resuming the Claude Agent session…")
    });
    let (text, _) = blocked(&panel, cx).unwrap();
    assert_eq!(text, "This Claude Agent session can't be resumed.");
    // The transcript stays.
    let view = view(&panel, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.conversation().turns.len(), 1);
        assert_eq!(view.conversation().turns[0].text(), "Hello.");
    });
}

/// Every `.json` file under `dir`.
fn walk_json(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                found.push(path);
            }
        }
    }
    found
}

/// Where `task`'s output lands once it's done.
fn landing<T: 'static>(task: Task<T>, cx: &mut VisualTestContext) -> Rc<RefCell<Option<T>>> {
    let out = Rc::new(RefCell::new(None));
    let slot = out.clone();
    cx.update(|_, cx| {
        cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
            .detach()
    });
    out
}

fn wait<T: 'static>(task: Task<T>, cx: &mut VisualTestContext) -> T {
    let out = landing(task, cx);
    until(cx, |_| out.borrow().is_some());
    out.take().unwrap()
}

fn host(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<AcpHost> {
    cx.update(|_, cx| AcpHost::of(workbench, cx))
}

fn asking(host: &Entity<AcpHost>, chat: ChatId, cx: &mut VisualTestContext) -> Vec<String> {
    host.read_with(cx, |host, _| host.asking(chat))
}

/// Prompts `chat` with `text`: where its stop reason lands.
fn prompt(
    host: &Entity<AcpHost>,
    chat: ChatId,
    text: &str,
    cx: &mut VisualTestContext,
) -> Rc<RefCell<Option<Result<fe_acp::schema::StopReason, AgentState>>>> {
    let turn = host.update(cx, |host, cx| host.prompt(chat, vec![text.into()], cx));
    landing(turn, cx)
}

/// The audit log's lines about `target`, for the folder at `root`.
fn audited(root: &Path, target: &str, cx: &mut VisualTestContext) -> Vec<Value> {
    let file = cx.update(|_, cx| {
        AuditLog::of(cx).run_pending();
        file_for(root, cx).expect("a state directory")
    });
    let text = read_log(&file).unwrap_or_default();
    (text.lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["target"] == target)
        .collect()
}

/// Carried F18: a deny with no reject option offered, an answer the prompt
/// doesn't offer, and a request cancelled while it waited in the queue each
/// go as `Cancelled` and are audited once, as cancelled.
#[gpui::test]
fn cancelled_permission_answers_are_audited_once_as_cancelled(cx: &mut TestAppContext) {
    let dirs = dirs();
    let script = json!({ "turns": [
        { "permission": "one", "no_reject": true },
        { "permission": "two" },
        { "permission": "three", "wait_for_cancel": true },
    ]});
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (workbench, _, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    let chat = ChatId::new();
    let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
    wait(started, cx).expect("a session");

    // Deny, with no reject option to send: `Cancelled` goes instead.
    let turn = prompt(&host, chat, "Go", cx);
    until(cx, |cx| asking(&host, chat, cx) == ["one"]);
    host.update(cx, |host, cx| {
        host.answer(chat, "one", PermissionAnswer::Deny, cx)
    });
    until(cx, |_| turn.borrow().is_some());

    // An option the prompt never offered.
    let turn = prompt(&host, chat, "Go", cx);
    until(cx, |cx| asking(&host, chat, cx) == ["two"]);
    let answer = PermissionAnswer::Option("not-offered".to_owned());
    host.update(cx, |host, cx| host.answer(chat, "two", answer, cx));
    until(cx, |_| turn.borrow().is_some());

    // Cancelled while the request waits in the queue, unseen.
    let turn = prompt(&host, chat, "Go", cx);
    until(cx, |_| recorded(&record, "session/prompt").len() == 3);
    thread::sleep(Duration::from_millis(200));
    host.update(cx, |host, cx| host.cancel(chat, cx));
    until(cx, |_| turn.borrow().is_some());

    for tool in ["one", "two"] {
        let answers = recorded(&record, &format!("answer:{tool}"));
        assert_eq!(answers, [json!({ "outcome": "cancelled" })], "{tool}");
    }
    for tool in ["one", "two", "three"] {
        let lines = audited(dirs.root.path(), tool, cx);
        assert_eq!(lines.len(), 1, "{tool}: {lines:?}");
        assert_eq!(lines[0]["decision"], "cancelled", "{tool}");
    }
}

/// Carried F19: two chats share one adapter, each in its own session, lane
/// and worktree; each one's requests reach it alone, and the other goes on
/// once one closes.
#[gpui::test]
fn two_chats_share_one_adapter_in_their_own_sessions_and_lanes(cx: &mut TestAppContext) {
    let dirs = dirs();
    let bash = |file: &str| json!({ "bash": { "command": format!("echo hi > {file}") } });
    let script = json!({ "turns": [bash("first.txt"), bash("second.txt"), bash("again.txt")] });
    let (launcher, record, connects) = counted_launcher(dirs.fake.path(), script);
    let (workbench, _, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    let (first, second) = (ChatId::new(), ChatId::new());
    for chat in [first, second] {
        let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
        wait(started, cx).expect("a session");
    }
    assert_eq!(connects.load(Ordering::SeqCst), 1);
    let of = |chat, cx: &mut VisualTestContext| {
        host.read_with(cx, |host, _| {
            (host.session(chat).unwrap(), host.worktree(chat).unwrap())
        })
    };
    let ((first_session, first_tree), (second_session, second_tree)) =
        (of(first, cx), of(second, cx));
    assert_ne!(first_session, second_session);
    assert_ne!(first_tree, second_tree);

    // Each chat's ask is its own, and its command runs in its worktree.
    let run = |chat, file: &str, tree: &Path, other, cx: &mut VisualTestContext| {
        let turn = prompt(&host, chat, "Go", cx);
        until(cx, |cx| asking(&host, chat, cx) == ["bash"]);
        assert!(asking(&host, other, cx).is_empty());
        host.update(cx, |host, cx| {
            host.answer(chat, "bash", PermissionAnswer::AllowOnce, cx)
        });
        until(cx, |_| turn.borrow().is_some());
        assert!(tree.join(file).exists(), "{file}");
    };
    run(first, "first.txt", &first_tree, second, cx);
    run(second, "second.txt", &second_tree, first, cx);
    assert!(!first_tree.join("second.txt").exists());
    assert!(!second_tree.join("first.txt").exists());

    // The first closes; the second goes on, on the same adapter.
    host.update(cx, |host, cx| host.close_chat(first, cx));
    draw(cx);
    run(second, "again.txt", &second_tree, first, cx);
    assert_eq!(connects.load(Ordering::SeqCst), 1);
    let prompts = recorded(&record, "session/prompt");
    let sessions: Vec<&Value> = prompts.iter().map(|prompt| &prompt["sessionId"]).collect();
    assert_eq!(
        sessions,
        [
            &json!(first_session.0.as_ref()),
            &json!(second_session.0.as_ref()),
            &json!(second_session.0.as_ref())
        ]
    );
}

/// Carried F20: a trusted folder that isn't a git repository is refused
/// as such before any adapter is launched.
#[gpui::test]
fn a_folder_outside_git_is_refused_before_the_adapter_launches(cx: &mut TestAppContext) {
    let plain = tempfile::tempdir_in(dunce::canonicalize(std::env::temp_dir()).unwrap()).unwrap();
    std::fs::write(plain.path().join("notes.txt"), "plans\n").unwrap();
    let dirs = Dirs {
        root: plain,
        ..dirs()
    };
    let (launcher, _, connects) = counted_launcher(dirs.fake.path(), json!({}));
    let (workbench, _, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    let started = host.update(cx, |host, cx| host.start_chat(ChatId::new(), cx));
    assert_eq!(wait(started, cx), Err(AgentState::NotAGitRepository));
    assert_eq!(connects.load(Ordering::SeqCst), 0);
}

/// Agent settings whose `run_command` permission is `level`.
fn run_command(level: &str) -> String {
    format!("[agents.permissions]\nrun_command = \"{level}\"\n")
}

/// Carried F5: after a reload under new settings failed and the settings
/// went back, the profile the adapter runs is unknown: the next turn loads
/// the session again first, and stopped (`close` false) or closed
/// meanwhile, never sends its prompt.
fn ended_after_a_failed_reload_and_a_revert(close: bool, cx: &mut TestAppContext) {
    let dirs = dirs();
    let config = tempfile::tempdir().unwrap();
    let (path, sender) = settings_file(config.path(), &run_command("ask"), cx);
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "failed_loads": 1,
        "load_gate": gate,
        "turns": [{ "updates": ["Never sent."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (workbench, _, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    let chat = ChatId::new();
    let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
    wait(started, cx).expect("a session");
    let rewrite = |text: &str, cx: &mut VisualTestContext| {
        std::fs::write(&path, text).unwrap();
        sender.send(vec![path.clone()]);
        draw(cx);
    };

    // Under new settings the reload fails, and the turn with it.
    rewrite(&run_command("deny"), cx);
    let turn = prompt(&host, chat, "Go", cx);
    until(cx, |_| turn.borrow().is_some());
    assert!(turn.take().unwrap().is_err());

    // Back as they were: the session is loaded again all the same, and the
    // turn ends while that load is in flight.
    rewrite(&run_command("ask"), cx);
    let turn = prompt(&host, chat, "Go", cx);
    until(cx, |_| recorded(&record, "session/load").len() == 2);
    host.update(cx, |host, cx| {
        if close {
            host.close_chat(chat, cx)
        } else {
            host.cancel(chat, cx)
        }
    });
    std::fs::write(&gate, "").unwrap();
    until(cx, |_| turn.borrow().is_some());
    assert_eq!(
        turn.take().unwrap(),
        Ok(fe_acp::schema::StopReason::Cancelled)
    );
    // The load's answer came; nothing more goes.
    thread::sleep(Duration::from_millis(100));
    draw(cx);
    assert_eq!(recorded(&record, "session/prompt"), Vec::<Value>::new());
}

#[gpui::test]
fn a_turn_stopped_after_a_failed_reload_and_a_revert_never_prompts(cx: &mut TestAppContext) {
    ended_after_a_failed_reload_and_a_revert(false, cx);
}

#[gpui::test]
fn a_chat_closed_after_a_failed_reload_and_a_revert_never_prompts(cx: &mut TestAppContext) {
    ended_after_a_failed_reload_and_a_revert(true, cx);
}

/// Saves a Claude Agent chat of one turn, and shows a new chat: the
/// saved one's id.
fn saved_chat(panel: &Entity<ChatPanel>, dirs: &Dirs, cx: &mut VisualTestContext) -> ChatId {
    click("chat-agent-choice", cx);
    send(panel, "Hi", cx);
    until(cx, |cx| finished(panel, 1, cx));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    click("chat-new", cx);
    id
}

fn reopen(panel: &Entity<ChatPanel>, id: ChatId, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        panel.update(cx, |panel, cx| panel.open_chat_from_history(id, window, cx))
    });
    draw(cx);
}

fn texts(panel: &Entity<ChatPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    let view = view(panel, cx);
    view.read_with(cx, |view, _| {
        (view.conversation().turns.iter())
            .map(|turn| turn.text())
            .collect()
    })
}

/// Lets `time` of real time pass, the app running.
fn pass(time: Duration, cx: &mut VisualTestContext) {
    let start = Instant::now();
    until(cx, |_| start.elapsed() >= time);
}

/// Review F6, F7: a replay of no history replaces the saved transcript
/// all the same, and a title the adapter sends as it loads is the chat's.
#[gpui::test]
fn an_empty_replay_replaces_the_saved_transcript_and_its_title_applies(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "load_gate": gate,
        "replay": [{ "sessionUpdate": "session_info_update", "title": "As loaded" }],
        "turns": [{ "updates": ["Hello."] }],
    });
    let (launcher, _) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let id = saved_chat(&panel, &dirs, cx);

    reopen(&panel, id, cx);
    assert_eq!(texts(&panel, cx), ["Hello."]);
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));
    assert_eq!(texts(&panel, cx), Vec::<String>::new());
    let view = view(&panel, cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.conversation().title.clone()),
        "As loaded"
    );
}

/// Review F6: when a turn loads its session again under new settings,
/// the replayed history isn't shown again but the title it sends is.
#[gpui::test]
fn a_reload_keeps_the_transcript_and_takes_the_title(cx: &mut TestAppContext) {
    let dirs = dirs();
    let config = tempfile::tempdir().unwrap();
    let (path, sender) = settings_file(config.path(), &run_command("ask"), cx);
    let script = json!({
        "replay": [
            { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Hi" } },
            { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Replayed." } },
            { "sessionUpdate": "session_info_update", "title": "Reloaded" },
        ],
        "turns": [{ "updates": ["One."] }, { "updates": ["Two."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    std::fs::write(&path, run_command("deny")).unwrap();
    sender.send(vec![path.clone()]);
    draw(cx);
    send(&panel, "Again", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(recorded(&record, "session/load").len(), 1);
    assert_eq!(texts(&panel, cx), ["One.", "Two."]);
    until(cx, |_| {
        (saved_agent_chats(dirs.state.path()).first())
            .is_some_and(|chat| chat["acp"]["title"] == "Reloaded")
    });
}

/// Review F2: a turn's updates and a load's replay land before their
/// ends, however late the pump that hands them on runs.
#[gpui::test]
fn updates_land_before_the_turn_or_the_load_ends_with_the_pump_held(cx: &mut TestAppContext) {
    let dirs = dirs();
    let replay = json!([
        { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Hi" } },
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "As replayed." } },
    ]);
    let script = json!({
        "replay": replay,
        "turns": [{ "updates": ["One, ", "two, ", "three."] }],
    });
    let (launcher, _) = fake_launcher(dirs.fake.path(), script);
    let (workbench, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    host.read_with(cx, |host, _| host.hold_pump(true));

    click("chat-agent-choice", cx);
    send(&panel, "Count", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    assert_eq!(texts(&panel, cx), ["One, two, three."]);
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    click("chat-new", cx);

    reopen(&panel, id, cx);
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));
    assert_eq!(texts(&panel, cx), ["As replayed."]);
    host.read_with(cx, |host, _| host.hold_pump(false));
}

/// Review F3: a resume that ends after the user went on to another chat
/// doesn't land in it.
#[gpui::test]
fn a_resume_that_ends_after_another_chat_shows_leaves_it_be(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "load_gate": gate,
        "turns": [{ "updates": ["Hello."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let id = saved_chat(&panel, &dirs, cx);

    reopen(&panel, id, cx);
    until(cx, |_| recorded(&record, "session/load").len() == 1);
    click("chat-new", cx);
    let shown = panel.read_with(cx, |panel, _| panel.agent_chat());
    assert_ne!(shown, Some(id));
    std::fs::write(&gate, "").unwrap();
    until(cx, |_| !recorded(&record, "session/close").is_empty());
    pass(Duration::from_millis(100), cx);
    assert_eq!(panel.read_with(cx, |panel, _| panel.agent_chat()), shown);
    assert_eq!(texts(&panel, cx), Vec::<String>::new());
    assert_eq!(blocked(&panel, cx), None);
}

fn stop(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.dispatch_action(Box::new(StopReply), cx));
    draw(cx);
}

/// Review F1: Stop while the chat's session opens: the prompt never goes,
/// and nothing else is sent until the opening ended.
#[gpui::test]
fn stop_while_the_session_opens_never_sends_the_prompt(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("opened");
    let script = json!({ "new_gate": gate, "turns": [{ "updates": ["Next."] }] });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Never", cx);
    until(cx, |_| !recorded(&record, "session/new").is_empty());

    stop(cx);
    let stopping = Some(("Stopping the Claude Agent turn…".to_owned(), None));
    assert_eq!(blocked(&panel, cx), stopping);
    send(&panel, "Too soon", cx);
    assert_eq!(composer(&panel, cx), "Too soon");
    view(&panel, cx).update(cx, |view, cx| view.set_composer_text("", cx));

    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| !busy(&panel, cx));
    assert_eq!(blocked(&panel, cx), None);
    assert_eq!(recorded(&record, "session/prompt"), Vec::<Value>::new());

    // The next send goes in the session that opened.
    send(&panel, "Next", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    let prompts = recorded(&record, "session/prompt");
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0]["prompt"].to_string().contains("Next"));
    assert_eq!(texts(&panel, cx)[1], "Next.");
}

/// Review F1: after Stop, nothing is sent until the turn's cancellation
/// ended it.
#[gpui::test]
fn after_stop_no_send_goes_until_the_cancellation_ends_the_turn(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("cancelled");
    let script = json!({
        "turns": [
            { "updates": ["Working"], "wait_for_cancel": true, "cancel_gate": gate },
            { "updates": ["Next."] },
        ],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Working"]);

    stop(cx);
    until(cx, |_| !recorded(&record, "session/cancel").is_empty());
    pass(Duration::from_millis(50), cx);
    assert_eq!(
        blocked(&panel, cx),
        Some(("Stopping the Claude Agent turn…".to_owned(), None))
    );
    send(&panel, "Too soon", cx);
    assert_eq!(recorded(&record, "session/prompt").len(), 1);

    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));
    // The draft was kept; it goes now.
    send(&panel, "Too soon", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(recorded(&record, "session/prompt").len(), 2);
    assert_eq!(texts(&panel, cx), ["Working", "Next."]);
}

/// Review F4: a deleted Claude Agent chat isn't saved again, whether it
/// was deleted in its first turn or with a later one under way.
#[gpui::test]
fn a_deleted_agent_chat_is_not_saved_again(cx: &mut TestAppContext) {
    let dirs = dirs();
    let script = json!({
        "turns": [
            { "updates": ["Working"], "wait_for_cancel": true },
            { "updates": ["Hello."] },
            { "updates": ["Working"], "wait_for_cancel": true },
        ],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let delete = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| panel.update(cx, |panel, cx| panel.delete_shown_chat(window, cx)));
        draw(cx);
    };

    // In its first turn.
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Working"]);
    delete(cx);
    until(cx, |_| !recorded(&record, "session/close").is_empty());
    pass(Duration::from_millis(100), cx);
    assert_eq!(saved_agent_chats(dirs.state.path()), Vec::<Value>::new());

    // Saved once, then deleted with its next turn under way.
    click("chat-new", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    until(cx, |_| saved_agent_chats(dirs.state.path()).len() == 1);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Hello.", "Working"]);
    delete(cx);
    until(cx, |_| recorded(&record, "session/close").len() == 2);
    pass(Duration::from_millis(100), cx);
    assert_eq!(saved_agent_chats(dirs.state.path()), Vec::<Value>::new());
}

/// Review F5: a Claude Agent reply's path-labelled code blocks aren't the
/// API chat's to apply or review.
#[gpui::test]
fn a_hosted_replys_code_blocks_are_not_applied(cx: &mut TestAppContext) {
    let dirs = dirs();
    let reply = "Here:\n\n```go path=a.go\npackage x\n```\n\n```go path=b.go\npackage y\n```\n";
    let script = json!({ "turns": [{ "updates": [reply] }] });
    let (launcher, _) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Write them", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    // The blocks are drawn, with Copy but no Apply, and no Review Changes.
    for block in ["0-0", "0-1"] {
        let (code, copy, apply) = (
            format!("chat-code-{block}"),
            format!("chat-copy-{block}"),
            format!("chat-apply-{block}"),
        );
        assert!(cx.debug_bounds(code.leak()).is_some(), "{block} drawn");
        assert!(cx.debug_bounds(copy.leak()).is_some(), "{block} has Copy");
        assert!(
            cx.debug_bounds(apply.leak()).is_none(),
            "{block} has no Apply"
        );
    }
    assert!(cx.debug_bounds("chat-review-changes-0").is_none());
    let view = view(&panel, cx);
    view.update(cx, |_, cx| {
        cx.emit(ChatViewEvent::ApplyBlock { turn: 0, block: 0 });
        cx.emit(ChatViewEvent::ReviewChanges { turn: 0 });
    });
    pass(Duration::from_millis(50), cx);
    assert!(view.read_with(cx, |view, _| view.block_state(0, 0).is_none()));
    assert!(!dirs.root.path().join("a.go").exists());
}

/// Review F8: Retry on "Sandbox loosened" checks Claude Code's settings
/// again: unchanged, the state stays; put right, it goes and sends go.
#[gpui::test]
fn retry_checks_loosened_settings_again(cx: &mut TestAppContext) {
    let dirs = dirs();
    let script = json!({ "turns": [{ "updates": ["One."] }, { "updates": ["Two."] }] });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    let settings = dirs.fake.path().join("claude/settings.json");
    std::fs::write(&settings, "not json").unwrap();
    let loosened = |cx: &mut VisualTestContext| {
        blocked(&panel, cx)
            .is_some_and(|(text, _)| text.starts_with("A Claude Code settings file doesn't parse"))
    };
    send(&panel, "Again", cx);
    until(cx, |cx| loosened(cx) && !busy(&panel, cx));

    // Unchanged: still refused.
    click("chat-blocked-action-0", cx);
    until(cx, |cx| !busy(&panel, cx));
    assert!(loosened(cx), "{:?}", blocked(&panel, cx));

    // Put right: the state goes, and the prompt is sent.
    std::fs::write(&settings, "{}").unwrap();
    click("chat-blocked-action-0", cx);
    until(cx, |cx| !busy(&panel, cx));
    assert_eq!(blocked(&panel, cx), None);
    view(&panel, cx).update(cx, |view, cx| view.set_composer_text("", cx));
    send(&panel, "Again", cx);
    until(cx, |cx| finished(&panel, 3, cx));
    assert_eq!(recorded(&record, "session/prompt").len(), 2);
}

/// Round 3 F1: after Stop, a state in place of the send and its Retry
/// don't take over the turn still ending: no send goes until it ended, and
/// Retry then works.
#[gpui::test]
fn retry_after_stop_waits_for_the_cancellation(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("cancelled");
    let script = json!({
        "turns": [
            { "updates": ["Working"], "wait_for_cancel": true, "cancel_gate": gate },
            { "updates": ["Next."] },
        ],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (workbench, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Working"]);
    stop(cx);
    until(cx, |_| !recorded(&record, "session/cancel").is_empty());

    // A state comes meanwhile; its Retry waits.
    let chat = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    let host = host(&workbench, cx);
    host.update(cx, |_, cx| {
        cx.emit(AcpHostEvent::State {
            chat,
            state: Some(AgentState::Disconnected { stderr: Vec::new() }),
        })
    });
    draw(cx);
    let disconnected = Some(("Claude Agent stopped.".to_owned(), None));
    assert_eq!(blocked(&panel, cx), disconnected);
    click("chat-blocked-action-0", cx);
    assert!(busy(&panel, cx), "the turn is still under way");
    send(&panel, "Too soon", cx);
    assert_eq!(recorded(&record, "session/prompt").len(), 1);

    // The turn ends; the state stays until Retry, which now checks again.
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| !busy(&panel, cx));
    assert_eq!(blocked(&panel, cx), disconnected);
    click("chat-blocked-action-0", cx);
    until(cx, |cx| !busy(&panel, cx));
    assert_eq!(blocked(&panel, cx), None);
    send(&panel, "Too soon", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(texts(&panel, cx), ["Working", "Next."]);
}

/// Round 3 F2: what the adapter sent before its connection ended lands in
/// its turn, however late the pump runs.
#[gpui::test]
fn the_last_updates_before_the_connection_ends_land_with_the_pump_held(cx: &mut TestAppContext) {
    let dirs = dirs();
    let script = json!({ "turns": [{ "updates": ["Last ", "words."], "wait_for_cancel": true }] });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (workbench, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let host = host(&workbench, cx);
    host.read_with(cx, |host, _| host.hold_pump(true));
    click("chat-agent-choice", cx);
    send(&panel, "Go", cx);
    // Its updates sent, and queued; then its connection ends, unanswered.
    until(cx, |_| !recorded(&record, "session/prompt").is_empty());
    pass(Duration::from_millis(200), cx);
    host.update(cx, |host, cx| host.end_connection(cx));
    until(cx, |cx| finished(&panel, 1, cx) && !busy(&panel, cx));
    assert_eq!(texts(&panel, cx), ["Last words."]);
    until(cx, |_| {
        (saved_agent_chats(dirs.state.path()).first())
            .is_some_and(|chat| chat["acp"]["transcript"][0]["reply"] == "Last words.")
    });
    host.read_with(cx, |host, _| host.hold_pump(false));
}

fn replayed() -> Value {
    json!([
        { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Hi" } },
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Replayed." } },
    ])
}

/// Round 3 F11: a chat closed and opened again while its session loads:
/// the first load ends, its session closed, before the second; only the
/// second's replay shows, and its session stays open.
#[gpui::test]
fn a_chat_reopened_while_its_session_loads_takes_the_second_load(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("loaded");
    let script = json!({
        "replay": replayed(),
        "load_gate": gate,
        "turns": [{ "updates": ["Hello."] }, { "updates": ["More."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let id = saved_chat(&panel, &dirs, cx);
    let closes = recorded(&record, "session/close").len();

    reopen(&panel, id, cx);
    until(cx, |_| recorded(&record, "session/load").len() == 1);
    click("chat-new", cx);
    reopen(&panel, id, cx);
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));
    assert_eq!(texts(&panel, cx), ["Replayed."]);
    assert_eq!(recorded(&record, "session/load").len(), 2);
    assert_eq!(recorded(&record, "session/close").len(), closes + 1);

    // Its session is open: the next prompt goes without another load.
    send(&panel, "More", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(texts(&panel, cx), ["Replayed.", "More."]);
    assert_eq!(recorded(&record, "session/load").len(), 2);
    assert_eq!(recorded(&record, "session/close").len(), closes + 1);
}

/// Round 3 F11: a chat closed with its turn still ending and opened again
/// resumes once the turn ended, not "can't be resumed".
#[gpui::test]
fn a_chat_reopened_while_its_turn_ends_resumes_after_it(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("cancelled");
    let script = json!({
        "replay": replayed(),
        "turns": [
            { "updates": ["Working"], "wait_for_cancel": true, "cancel_gate": gate },
            { "updates": ["Next."] },
        ],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Working"]);
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    click("chat-new", cx);
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());

    reopen(&panel, id, cx);
    pass(Duration::from_millis(100), cx);
    assert_eq!(
        blocked(&panel, cx),
        Some(("Resuming the Claude Agent session…".to_owned(), None))
    );
    assert_eq!(recorded(&record, "session/load"), Vec::<Value>::new());
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));
    assert_eq!(recorded(&record, "session/load").len(), 1);
    assert_eq!(texts(&panel, cx), ["Replayed."]);
    send(&panel, "Next", cx);
    until(cx, |cx| finished(&panel, 2, cx));
    assert_eq!(texts(&panel, cx), ["Replayed.", "Next."]);
}

/// Round 3 F12: a model pick and a mode pick under way together each
/// land, whichever answers first.
#[gpui::test]
fn overlapping_option_and_mode_picks_both_land(cx: &mut TestAppContext) {
    let dirs = dirs();
    let (config_gate, mode_gate) = (
        dirs.fake.path().join("config"),
        dirs.fake.path().join("mode"),
    );
    let mut script = options_script();
    script["config_gate"] = json!(config_gate);
    script["mode_gate"] = json!(mode_gate);
    let (launcher, _) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let label =
        |cx: &mut VisualTestContext| panel.read_with(cx, |panel, cx| panel.picker_label(cx));
    let current = |row: usize, cx: &mut VisualTestContext| {
        panel.read_with(cx, |panel, _| panel.agent_picker()[row].1)
    };
    let pick = |row: &'static str, cx: &mut VisualTestContext| {
        click("chat-model-picker", cx);
        click(row, cx);
    };
    click("chat-agent-choice", cx);
    send(&panel, "Go", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    // The model's answer comes after the mode's.
    std::fs::write(&mode_gate, "").unwrap();
    pick("chat-agent-row-1", cx);
    pick("chat-agent-row-5", cx);
    until(cx, |cx| current(5, cx));
    assert_eq!(label(cx), "Opus · High");
    std::fs::write(&config_gate, "").unwrap();
    until(cx, |cx| label(cx) == "Sonnet · High");
    assert!(current(5, cx));

    // The mode's answer comes after the effort's.
    std::fs::remove_file(&mode_gate).unwrap();
    pick("chat-agent-row-6", cx);
    pick("chat-agent-row-2", cx);
    until(cx, |cx| label(cx) == "Sonnet · Low");
    assert!(current(5, cx));
    std::fs::write(&mode_gate, "").unwrap();
    until(cx, |cx| current(6, cx));
    assert_eq!(label(cx), "Sonnet · Low");
}

/// Round 3 F13: text and thinking that come after Stop, before the
/// cancellation's response, are neither shown nor saved.
#[gpui::test]
fn chunks_after_stop_are_neither_shown_nor_saved(cx: &mut TestAppContext) {
    let dirs = dirs();
    let gate = dirs.fake.path().join("cancelled");
    let late = json!([
        { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": " and more" } },
        { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Hmm." } },
    ]);
    let turn = json!({
        "updates": ["Shown"],
        "wait_for_cancel": true,
        "cancel_gate": gate,
        "after_cancel": late,
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), json!({ "turns": [turn] }));
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Shown"]);
    stop(cx);
    until(cx, |_| !recorded(&record, "session/cancel").is_empty());
    pass(Duration::from_millis(100), cx);
    std::fs::write(&gate, "").unwrap();
    until(cx, |cx| blocked(&panel, cx).is_none() && !busy(&panel, cx));

    assert_eq!(texts(&panel, cx), ["Shown"]);
    let view = view(&panel, cx);
    assert!(view.read_with(cx, |view, _| {
        view.conversation().turns[0].thinking().is_empty()
    }));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let saved = &saved_agent_chats(dirs.state.path())[0]["acp"]["transcript"][0];
    assert_eq!(saved["reply"], "Shown");
    assert!(
        saved["thinking"].as_str().unwrap_or_default().is_empty(),
        "{saved}"
    );
}

/// Reopens saved chat `id` while a close of its session is held at `gate`
/// (`closes` closes recorded with it): nothing loads until the close is
/// answered; then it resumes, and its session stays open for the next send.
fn reopened_after_the_close(
    panel: &Entity<ChatPanel>,
    id: ChatId,
    gate: &Path,
    record: &Path,
    closes: usize,
    cx: &mut VisualTestContext,
) {
    until(cx, |_| recorded(record, "session/close").len() == closes);
    let loads = recorded(record, "session/load").len();
    reopen(panel, id, cx);
    pass(Duration::from_millis(150), cx);
    assert_eq!(
        recorded(record, "session/load").len(),
        loads,
        "no load before the close"
    );
    assert_eq!(
        blocked(panel, cx),
        Some(("Resuming the Claude Agent session…".to_owned(), None))
    );
    std::fs::write(gate, "").unwrap();
    until(cx, |cx| blocked(panel, cx).is_none() && !busy(panel, cx));
    assert_eq!(recorded(record, "session/load").len(), loads + 1);
    assert_eq!(texts(panel, cx), ["Replayed."]);
    send(panel, "More", cx);
    until(cx, |cx| finished(panel, 2, cx));
    assert_eq!(recorded(record, "session/load").len(), loads + 1);
    assert_eq!(recorded(record, "session/close").len(), closes);
}

/// Round 4 F11: reopened while an undone load's session/close is under way.
#[gpui::test]
fn a_chat_reopened_while_an_undone_loads_close_is_answered_loads_after_it(cx: &mut TestAppContext) {
    let dirs = dirs();
    let (load_gate, close_gate) = (
        dirs.fake.path().join("loaded"),
        dirs.fake.path().join("closed"),
    );
    std::fs::write(&close_gate, "").unwrap();
    let script = json!({
        "replay": replayed(),
        "load_gate": load_gate,
        "close_gate": close_gate,
        "turns": [{ "updates": ["Hello."] }, { "updates": ["More."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let id = saved_chat(&panel, &dirs, cx);
    let closes = recorded(&record, "session/close").len();

    // Its load, made obsolete by a close; its undo's close held.
    reopen(&panel, id, cx);
    until(cx, |_| recorded(&record, "session/load").len() == 1);
    std::fs::remove_file(&close_gate).unwrap();
    click("chat-new", cx);
    std::fs::write(&load_gate, "").unwrap();
    reopened_after_the_close(&panel, id, &close_gate, &record, closes + 1, cx);
}

/// Round 4 F11: reopened while the close of a chat whose turn was
/// cancelled is under way.
#[gpui::test]
fn a_chat_reopened_while_its_cancelled_turns_close_is_answered_loads_after_it(
    cx: &mut TestAppContext,
) {
    let dirs = dirs();
    let close_gate = dirs.fake.path().join("closed");
    std::fs::write(&close_gate, "").unwrap();
    let script = json!({
        "replay": replayed(),
        "close_gate": close_gate,
        "turns": [
            { "updates": ["Working"], "wait_for_cancel": true },
            { "updates": ["More."] },
        ],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Long", cx);
    until(cx, |cx| texts(&panel, cx) == ["Working"]);
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    std::fs::remove_file(&close_gate).unwrap();
    click("chat-new", cx);
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    reopened_after_the_close(&panel, id, &close_gate, &record, 1, cx);
}

/// Round 4 F11: reopened while an idle chat's close is under way.
#[gpui::test]
fn a_chat_reopened_while_its_close_is_answered_loads_after_it(cx: &mut TestAppContext) {
    let dirs = dirs();
    let close_gate = dirs.fake.path().join("closed");
    std::fs::write(&close_gate, "").unwrap();
    let script = json!({
        "replay": replayed(),
        "close_gate": close_gate,
        "turns": [{ "updates": ["Hello."] }, { "updates": ["More."] }],
    });
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    click("chat-agent-choice", cx);
    send(&panel, "Hi", cx);
    until(cx, |cx| finished(&panel, 1, cx));
    until(cx, |_| !saved_agent_chats(dirs.state.path()).is_empty());
    let id = panel.read_with(cx, |panel, _| panel.agent_chat()).unwrap();
    std::fs::remove_file(&close_gate).unwrap();
    click("chat-new", cx);
    reopened_after_the_close(&panel, id, &close_gate, &record, 1, cx);
}

/// Round 4 F14: a pick whose answer is late still lands when a later pick
/// of its kind is refused, for options and for modes.
#[gpui::test]
fn a_late_pick_lands_after_a_later_one_is_refused(cx: &mut TestAppContext) {
    let dirs = dirs();
    let (config_gate, mode_gate) = (
        dirs.fake.path().join("config"),
        dirs.fake.path().join("mode"),
    );
    let mut script = options_script();
    script["config_gate"] = json!(config_gate);
    script["mode_gate"] = json!(mode_gate);
    script["refused_values"] = json!(["low", "plan"]);
    let (launcher, record) = fake_launcher(dirs.fake.path(), script);
    let (_, panel, cx) = open_chat(&dirs, launcher, true, cx);
    let label =
        |cx: &mut VisualTestContext| panel.read_with(cx, |panel, cx| panel.picker_label(cx));
    let current = |row: usize, cx: &mut VisualTestContext| {
        panel.read_with(cx, |panel, _| panel.agent_picker()[row].1)
    };
    let pick = |row: &'static str, cx: &mut VisualTestContext| {
        click("chat-model-picker", cx);
        click(row, cx);
    };
    click("chat-agent-choice", cx);
    send(&panel, "Go", cx);
    until(cx, |cx| finished(&panel, 1, cx));

    // Sonnet's answer is late; Low is refused meanwhile.
    pick("chat-agent-row-1", cx);
    pick("chat-agent-row-2", cx);
    until(cx, |_| {
        recorded(&record, "session/set_config_option").len() == 2
    });
    pass(Duration::from_millis(100), cx);
    assert_eq!(label(cx), "Opus · High");
    std::fs::write(&config_gate, "").unwrap();
    until(cx, |cx| label(cx) == "Sonnet · High");

    // Accept Edits' answer is late; Plan is refused meanwhile.
    pick("chat-agent-row-5", cx);
    pick("chat-agent-row-6", cx);
    until(cx, |_| recorded(&record, "session/set_mode").len() == 2);
    pass(Duration::from_millis(100), cx);
    assert!(current(4, cx));
    std::fs::write(&mode_gate, "").unwrap();
    until(cx, |cx| current(5, cx));
    assert!(!current(6, cx));
}
