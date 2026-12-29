//! The guided setup in a headless window, over the chooser's fake
//! preflight (`chat_onboarding`'s test helpers): its steps from what the
//! preflight found, their buttons (clipboard, page, terminal), Retry, the
//! composer's text kept through it, and the login step under the panel's
//! Not logged in state. The terminal logs input without executing it.
//! The folders are temporary, with `.txt` files only, so no language server
//! starts; no Claude Agent send reaches an adapter (a refusing launcher).

use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use fe_acp::{
    AgentState,
    claude_settings::Environment,
    preflight::{Preflight, Report},
};
use fe_chat_view::{SetupStep, StepAction, StepStatus};
use fe_config::{TerminalProfileSettings, TerminalSettings};
use gpui::{
    Entity, Focusable as _, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext,
    point, px,
};

use super::{
    ADAPTER_STEP, CLAUDE_STEP, INSTALL_ADAPTER, INSTALL_CLAUDE, INSTALL_PAGE, LOG_IN, LOGIN_STEP,
};
use crate::{
    ChatPanel,
    acp_host::AcpLauncher,
    chat_onboarding::{
        found,
        tests::{
            click, draw, fake_preflight, open_chat, read_only, refused, steps_shown, try_send, view,
        },
    },
    terminal_panel::terminal_tabs_tests::{dock_shown, sessions, terminal},
    tests::committed_repo,
};

/// The shown chat's guided setup step `id`, if it shows.
fn step(panel: &Entity<ChatPanel>, id: &str, cx: &mut VisualTestContext) -> Option<SetupStep> {
    let view = view(panel, cx);
    view.read_with(cx, |view, _| {
        if !view.setup_steps_shown() {
            return None;
        }
        (view.setup_steps()?.steps.iter())
            .find(|step| step.id == id)
            .cloned()
    })
}

/// Scrolls the guided setup until `selector`, one of its buttons, is
/// inside it, then clicks it:
/// a narrow panel wraps the steps taller than it.
fn click_step(selector: &'static str, cx: &mut VisualTestContext) {
    for _ in 0..20 {
        let steps = cx
            .debug_bounds("chat-setup-steps")
            .expect("the guided setup");
        let target = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} drawn"));
        if steps.contains(&target.origin) && steps.contains(&target.bottom_right()) {
            return click(selector, cx);
        }
        // Down to one below, up to one above.
        let by = if target.origin.y > steps.origin.y {
            -100.
        } else {
            100.
        };
        cx.simulate_event(ScrollWheelEvent {
            position: steps.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..ScrollWheelEvent::default()
        });
        draw(cx);
    }
    panic!("{selector} never scrolled into view");
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// Claude Agent sessions refused with `state` before any adapter starts.
fn refusing(state: AgentState, cx: &mut VisualTestContext) {
    let launcher = AcpLauncher {
        connect: Arc::new(move |_, _| Err(state.clone())),
        environment: Environment {
            managed_dirs: Vec::new(),
            managed_preferences: Vec::new(),
            user_config_dir: None,
            uninspectable_platform: None,
        },
        git: "git".into(),
    };
    cx.update(|_, cx| cx.set_global(launcher));
}

/// How far the app's clock moves each time [`until`] looks.
const TICK: Duration = Duration::from_millis(25);

/// Draws, letting real time and the app's clock pass, until `done`.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        cx.executor().advance_clock(TICK);
        thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn missing_claude_shows_install_step_with_link_and_command(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (_, panel, cx) = open_chat(root.path(), true, cx);

    // Choosing Claude Agent, which needs setup, opens its guided setup.
    click("chat-setup-choose-claude-agent", cx);
    assert!(view(&panel, cx).read_with(cx, |view, _| view.is_hosted()));
    assert!(steps_shown(cx));
    assert!(cx.debug_bounds("chat-no-key").is_none());

    // Install Claude Code, to do: the page, and the command to copy.
    let claude = step(&panel, CLAUDE_STEP, cx).expect("the Claude Code step");
    assert_eq!(claude.status, StepStatus::ToDo);
    assert!(
        claude.detail.contains("`claude` wasn't found"),
        "{claude:?}"
    );
    assert_eq!(claude.command.as_deref(), Some(INSTALL_CLAUDE));
    assert_eq!(
        claude.actions,
        [
            StepAction::OpenUrl(INSTALL_PAGE.into()),
            StepAction::Copy(INSTALL_CLAUDE.into()),
        ]
    );
    click_step("chat-setup-step-link-claude", cx);
    assert_eq!(cx.opened_url().as_deref(), Some(INSTALL_PAGE));
    click_step("chat-setup-step-copy-claude", cx);
    assert_eq!(clipboard(cx).as_deref(), Some(INSTALL_CLAUDE));

    // The adapter, found: done, with where and which version.
    let adapter = step(&panel, ADAPTER_STEP, cx).expect("the adapter step");
    assert_eq!(
        adapter.status,
        StepStatus::Done(Some("/bin/true (0.106.1)".into()))
    );
    assert!(adapter.actions.is_empty());
    // Logging in, which can't be known: listed, unmarked.
    let login = step(&panel, LOGIN_STEP, cx).expect("the login step");
    assert_eq!(login.status, StepStatus::Unknown);
    assert_eq!(login.actions, [StepAction::OpenTerminal(LOG_IN.into())]);
    assert!(cx.debug_bounds("chat-setup-step-status-login").is_none());
}

#[gpui::test]
fn missing_adapter_offers_copy_and_open_terminal(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    host.adapter.set(false);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    terminal(&workbench, cx).update(cx, |terminal, _| terminal.set_shell("/bin/sh", &[]));
    click("chat-setup-choose-claude-agent", cx);

    // Claude Code found; the adapter to install.
    let claude = step(&panel, CLAUDE_STEP, cx).expect("the Claude Code step");
    assert_eq!(
        claude.status,
        StepStatus::Done(Some("/bin/true (2.1.3)".into()))
    );
    let adapter = step(&panel, ADAPTER_STEP, cx).expect("the adapter step");
    assert_eq!(adapter.status, StepStatus::ToDo);
    assert!(
        adapter.detail.contains("adapter wasn't found"),
        "{adapter:?}"
    );
    assert_eq!(adapter.command.as_deref(), Some(INSTALL_ADAPTER));
    assert_eq!(
        adapter.actions,
        [
            StepAction::Copy(INSTALL_ADAPTER.into()),
            StepAction::OpenTerminal(INSTALL_ADAPTER.into()),
        ]
    );
    click_step("chat-setup-step-copy-adapter", cx);
    assert_eq!(clipboard(cx).as_deref(), Some(INSTALL_ADAPTER));

    // Open Terminal starts a session in the terminal dock.
    assert!(sessions(&workbench, cx).is_empty());
    click_step("chat-setup-step-terminal-adapter", cx);
    assert_eq!(sessions(&workbench, cx).len(), 1);

    // Too old: the same step, saying so.
    let too_old = Preflight {
        claude: found(None),
        adapter: Report::TooOld {
            path: "/old/adapter".into(),
            version: (0, 90, 0),
            floor: (0, 106, 0),
        },
    };
    let adapter = super::steps(&too_old, false).expect("steps").steps[1].clone();
    assert!(adapter.detail.contains("0.90.0"), "{adapter:?}");
    assert_eq!(adapter.status, StepStatus::ToDo);
    assert!(matches!(adapter.actions[1], StepAction::OpenTerminal(_)));
}

#[gpui::test]
fn retry_reruns_preflight_and_enables_send(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    refusing(AgentState::NotLoggedIn, cx);
    click("chat-setup-choose-claude-agent", cx);
    assert_eq!(host.runs(), 2);
    assert!(steps_shown(cx));

    // Still missing: Retry checks again, and the steps stay.
    click_step("chat-setup-steps-retry", cx);
    assert_eq!(host.runs(), 3);
    assert!(steps_shown(cx));

    // Installed, the check held: Retry says it's checking, and does
    // nothing more meanwhile.
    host.claude.set(true);
    host.hold.set(true);
    click_step("chat-setup-steps-retry", cx);
    assert_eq!(host.runs(), 4);
    let chat = view(&panel, cx);
    assert!(chat.read_with(cx, |view, _| view.setup_steps().unwrap().checking));
    click_step("chat-setup-steps-retry", cx);
    assert_eq!(host.runs(), 4);
    try_send(&chat, "hello", cx);
    assert!(refused(&chat, "hello", cx));

    // Its answer: ready. The steps go, and Send sends.
    host.release(cx);
    assert!(!steps_shown(cx));
    assert!(chat.read_with(cx, |view, _| !view.setup_shown()));
    assert!(!read_only(&chat, cx));
    assert!(cx.debug_bounds("chat-transcript").is_some());
    try_send(&chat, "hello", cx);
    assert_eq!(
        chat.read_with(cx, |view, _| view.conversation().turns.len()),
        1
    );
}

#[gpui::test]
fn prompt_stays_in_the_composer(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    refusing(AgentState::NotLoggedIn, cx);
    click("chat-setup-choose-claude-agent", cx);
    assert!(steps_shown(cx));

    // Typed while the steps show: kept, and Enter sends nothing.
    let chat = view(&panel, cx);
    assert!(!read_only(&chat, cx));
    cx.update(|window, cx| window.focus(&chat.read(cx).composer().focus_handle(cx), cx));
    cx.simulate_input("fix the bug");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(refused(&chat, "fix the bug", cx));

    // Through the steps' buttons and a Retry that finds nothing new.
    click_step("chat-setup-step-copy-claude", cx);
    click_step("chat-setup-steps-retry", cx);
    assert!(steps_shown(cx));
    assert!(refused(&chat, "fix the bug", cx));

    // Ready: still there, and it sends.
    host.claude.set(true);
    click_step("chat-setup-steps-retry", cx);
    assert!(!steps_shown(cx));
    assert!(refused(&chat, "fix the bug", cx));
    cx.update(|window, cx| window.focus(&chat.read(cx).composer().focus_handle(cx), cx));
    cx.simulate_keystrokes("enter");
    draw(cx);
    let sent = chat.read_with(cx, |view, _| {
        let turn = view.conversation().turns.first().expect("sent");
        turn.user_content.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    assert_eq!(sent, "fix the bug");

    // Refused there, not logged in: back in the composer.
    let chat = view(&panel, cx);
    assert_eq!(
        chat.read_with(cx, |view, cx| view.composer_text(cx)),
        "fix the bug"
    );
}

#[gpui::test]
fn not_logged_in_state_links_to_the_login_step(cx: &mut TestAppContext) {
    let root = committed_repo(&[("a.txt", "one\n")]);
    fake_preflight(cx);
    let (_, panel, cx) = open_chat(root.path(), true, cx);
    refusing(AgentState::NotLoggedIn, cx);
    click("chat-setup-choose-claude-agent", cx);
    assert!(!steps_shown(cx));

    // Sent, and refused: the panel's Not logged in state, with the login
    // step under it.
    let chat = view(&panel, cx);
    try_send(&chat, "hello", cx);
    let text = chat
        .read_with(cx, |view, _| {
            view.send_blocked().map(|(text, _)| text.to_owned())
        })
        .expect("a state in place of the send");
    assert!(text.starts_with("Claude Code isn't logged in."), "{text}");
    assert!(cx.debug_bounds("chat-blocked").is_some());
    assert!(cx.debug_bounds("chat-setup-step-login").is_some());
    assert!(cx.debug_bounds("chat-setup-step-terminal-login").is_some());
    let login = chat.read_with(cx, |view, _| view.block_step().cloned());
    assert_eq!(login, Some(super::login_step()));

    // Another state: no login step.
    refusing(AgentState::AdapterNotInstalled, cx);
    click("chat-blocked-action-1", cx);
    let text = chat.read_with(cx, |view, _| {
        view.send_blocked().map(|(text, _)| text.to_owned())
    });
    assert!(text.is_some_and(|text| text.starts_with("Claude Agent needs the ACP adapter.")));
    assert!(cx.debug_bounds("chat-setup-step-login").is_none());
    assert_eq!(
        chat.read_with(cx, |view, _| view.block_step().cloned()),
        None
    );
}

#[gpui::test]
fn open_terminal_types_the_command_without_running_it(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = committed_repo(&[("a.txt", "one\n")]);
    let logs = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (workbench, _, cx) = open_chat(root.path(), true, cx);
    let (program, args) = logging_shell(logs.path());
    terminal(&workbench, cx).update(cx, |terminal, _| {
        terminal.set_shell(
            program,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    });
    click("chat-setup-choose-claude-agent", cx);

    click_step("chat-setup-step-terminal-login", cx);
    until(cx, "the command to be typed", |_| {
        read_logs(logs.path())
            .first()
            .is_some_and(|(_, typed)| typed == LOG_IN.as_bytes())
    });

    // In the home directory, never the folder.
    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    let logged = read_logs(logs.path());
    assert_eq!(logged.len(), 1);
    assert_eq!(Path::new(&logged[0].0), home);
    assert_ne!(Path::new(&logged[0].0), root.path().canonicalize().unwrap());
    // The command, and no line break: nothing ran. A while later, still.
    thread::sleep(Duration::from_millis(200));
    draw(cx);
    let typed = read_logs(logs.path()).pop().unwrap().1;
    assert_eq!(typed, LOG_IN.as_bytes());
    assert!(!typed.contains(&b'\r') && !typed.contains(&b'\n'));
    // The terminal dock shows the session.
    assert!(dock_shown(&workbench, cx));
}

/// A script that logs where it started to `<logs>/dir.<pid>`, then, raw,
/// every byte it's sent to `<logs>/typed.<pid>`.
fn logging_shell(logs: &Path) -> (&'static str, Vec<String>) {
    let logs = logs.display();
    if cfg!(windows) {
        // ConPTY has no stty. Read keys without waiting for Enter or
        // handing any of the setup commands to the shell for execution.
        let script = format!(
            r#"$dir = '{}'; [IO.File]::WriteAllText((Join-Path $dir ('dir.' + $PID)), [Environment]::CurrentDirectory); $file = Join-Path $dir ('typed.' + $PID); while ($true) {{ $key = [Console]::ReadKey($true); if ($key.KeyChar -ne [char]0) {{ [IO.File]::AppendAllText($file, [string]$key.KeyChar) }} }}"#,
            logs.to_string().replace('\'', "''")
        );
        (
            "powershell.exe",
            vec!["-NoProfile".into(), "-Command".into(), script],
        )
    } else {
        let script = format!("pwd -P > '{logs}/dir.'$$; stty raw -echo; cat > '{logs}/typed.'$$");
        ("/bin/sh", vec!["-c".into(), script])
    }
}

/// Each session's start directory and what it was sent so far, as their
/// shells logged them, in no order that means anything.
fn read_logs(logs: &Path) -> Vec<(String, Vec<u8>)> {
    let mut logged: Vec<_> = (fs::read_dir(logs).unwrap())
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let pid = name.strip_prefix("dir.")?.to_owned();
            let dir = fs::read_to_string(logs.join(&name)).unwrap_or_default();
            let typed = fs::read(logs.join(format!("typed.{pid}"))).unwrap_or_default();
            let dir = Path::new(dir.trim_end()).canonicalize().ok()?;
            Some((dir.display().to_string(), typed))
        })
        .collect();
    logged.sort_by(|a, b| a.1.cmp(&b.1));
    logged
}

/// Review F1: a default profile whose own folder is the workspace still
/// starts the setup's session in the home directory.
#[gpui::test]
fn a_profile_with_its_own_cwd_still_starts_in_home(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = committed_repo(&[("a.txt", "one\n")]);
    let logs = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    host.claude.set(false);
    let (workbench, _, cx) = open_chat(root.path(), true, cx);
    let (program, args) = logging_shell(logs.path());
    let settings = TerminalSettings {
        default_profile: "Dev".into(),
        profiles: vec![TerminalProfileSettings {
            name: "Dev".into(),
            command: program.into(),
            args,
            cwd: Some(root.path().to_string_lossy().into_owned()),
            env: Default::default(),
            icon: None,
        }],
        ..TerminalSettings::default()
    };
    workbench.update(cx, |workbench, cx| {
        workbench.set_terminal_settings(&settings, cx)
    });
    click("chat-setup-choose-claude-agent", cx);

    click_step("chat-setup-step-terminal-login", cx);
    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    until(cx, "the command to be typed", |_| {
        read_logs(logs.path())
            .first()
            .is_some_and(|(_, typed)| typed == LOG_IN.as_bytes())
    });
    let logged = read_logs(logs.path());
    assert_eq!(logged.len(), 1);
    // The profile's program, in home, not its own folder.
    assert_eq!(Path::new(&logged[0].0), home);
    assert_eq!(logged[0].1, LOG_IN.as_bytes());
}

/// Review F2: two Open Terminals, and a terminal the user starts, all before
/// any shell has started: each command goes to its own request's session,
/// and the user's gets nothing.
#[gpui::test]
fn overlapping_open_terminal_requests_each_type_into_their_own_session(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let root = committed_repo(&[("a.txt", "one\n")]);
    let logs = tempfile::tempdir().unwrap();
    let host = fake_preflight(cx);
    host.adapter.set(false);
    let (workbench, panel, cx) = open_chat(root.path(), true, cx);
    let (program, args) = logging_shell(logs.path());
    terminal(&workbench, cx).update(cx, |terminal, _| {
        terminal.set_shell(
            program,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    });
    click("chat-setup-choose-claude-agent", cx);
    assert!(steps_shown(cx));

    // Open Terminal for the adapter, then for logging in, then the user's own
    // new terminal (in the folder), with no time passing between.
    let chat = view(&panel, cx);
    chat.update(cx, |view, cx| {
        view.press_step_action(1, 1, cx);
        view.press_step_action(2, 0, cx);
    });
    let terminals = terminal(&workbench, cx);
    cx.update(|window, cx| terminals.update(cx, |terminal, cx| terminal.add(window, cx)));
    // All three there, each request's command queued in its own session
    // as it was made.
    assert_eq!(sessions(&workbench, cx).len(), 3);
    // Only the tab shown starts its shell: the user goes to each in turn.
    for ix in [2, 0, 1] {
        cx.update(|window, cx| {
            terminals.update(cx, |terminal, cx| terminal.activate(ix, window, cx))
        });
        draw(cx);
    }

    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    let root_dir = root.path().canonicalize().unwrap();
    until(
        cx,
        "the sessions to start and both commands to be typed",
        |_| {
            let logged = read_logs(logs.path());
            logged.len() == 3
                && logged.iter().all(|(dir, _)| !dir.is_empty())
                && logged.iter().filter(|(_, typed)| !typed.is_empty()).count() == 2
        },
    );
    // A while later, still only those.
    thread::sleep(Duration::from_millis(200));
    draw(cx);
    let logged = read_logs(logs.path());
    let expected = {
        let mut expected = vec![
            (root_dir.display().to_string(), Vec::new()),
            (
                home.display().to_string(),
                INSTALL_ADAPTER.as_bytes().to_vec(),
            ),
            (home.display().to_string(), LOG_IN.as_bytes().to_vec()),
        ];
        expected.sort_by(|a, b| a.1.cmp(&b.1));
        expected
    };
    assert_eq!(logged, expected);
}
