//! Setting up Claude Agent in the chat (T840, Claude Code onboarding card
//! 3): the guided setup an empty Claude Agent chat shows in place of the
//! chooser while the preflight found something to set up
//! (`fe_chat_view::setup_steps`; decision record
//! `docs/decisions/08ann3jy80-claude-agent-setup-steps.md`).
//!
//! | Step | Done when | To do: its buttons |
//! |---|---|---|
//! | Install Claude Code | the preflight found `claude` | Open Link (the install page), Copy (the install command) |
//! | Install the ACP adapter | it found the adapter, new enough | Copy, Open Terminal (`npm install -g …`) |
//! | Log in to Claude Code | never known before a session ("if you haven't") | Open Terminal (`claude auth login`) |
//!
//! Retry runs the preflight again through the chooser's
//! [`ChatOnboarding`]: once it passes the steps go, and what was typed in
//! the composer meanwhile sends. The panel's Not logged in state (the
//! agents record § 4, shown in place of the send) shows the login step
//! under it.
//!
//! **Open Terminal** starts a session of the workbench's own terminal in the
//! home directory, never the folder, and writes the command to its pty
//! with no line break: nothing runs until the user presses Return. Tenmoku
//! never runs an install or login command itself, never calls
//! `authenticate` and never reads credentials (the record's § 4, as the
//! user approved on 2026-11-13).
//!
//! [`ChatOnboarding`]: crate::chat_onboarding::ChatOnboarding

use std::path::PathBuf;

use fe_acp::preflight::{Preflight, Report};
use fe_chat_view::{ChatView, SetupStep, SetupSteps, StepAction, StepEvent, StepStatus};
use gpui::{App, ClipboardItem, Entity, SharedString, Window};
use kiln_l10n::{tr, verbatim};

use crate::{
    Workbench,
    chat_onboarding::{dotted, shown_version},
};

/// The page Claude Code's install docs lead with (checked 2026-12-07).
pub(crate) const INSTALL_PAGE: &str = verbatim!("https://code.claude.com/docs/en/setup");

/// The install command that page leads with: the native installer.
pub(crate) const INSTALL_CLAUDE: &str = verbatim!("curl -fsSL https://claude.ai/install.sh | bash");

/// The adapter's install command (the agents record § 4), which also
/// updates one too old.
pub(crate) const INSTALL_ADAPTER: &str =
    verbatim!("npm install -g @agentclientprotocol/claude-agent-acp");

/// Claude Code's login command for a shell, as its authentication docs give
/// it now (the record named `claude /login`; `/login` works only inside a
/// session).
pub(crate) const LOG_IN: &str = verbatim!("claude auth login");

/// The steps' ids.
pub(crate) const CLAUDE_STEP: &str = verbatim!("claude");
pub(crate) const ADAPTER_STEP: &str = verbatim!("adapter");
pub(crate) const LOGIN_STEP: &str = verbatim!("login");

/// The guided setup for what the preflight `found`, or `None` when nothing
/// is left to set up: `checking` while Retry's check runs.
pub(crate) fn steps(found: &Preflight, checking: bool) -> Option<SetupSteps> {
    let claude_missing = matches!(found.claude, Report::Missing { .. });
    let adapter_ready = matches!(found.adapter, Report::Found { .. });
    if !claude_missing && adapter_ready {
        return None;
    }
    Some(SetupSteps {
        heading: tr!("workbench-chat-setup-steps-heading"),
        hint: tr!("workbench-chat-setup-steps-hint"),
        steps: vec![
            claude_step(&found.claude),
            adapter_step(&found.adapter),
            login_step(),
        ],
        checking,
    })
}

/// Step 1: Claude Code, found or to install.
fn claude_step(report: &Report) -> SetupStep {
    let (status, detail, command, actions) = match report {
        Report::Missing { configured } => (
            StepStatus::ToDo,
            if *configured {
                tr!("workbench-chat-setup-claude-configured")
            } else {
                tr!("workbench-chat-setup-step-claude-missing")
            },
            Some(INSTALL_CLAUDE.into()),
            vec![
                StepAction::OpenUrl(INSTALL_PAGE.into()),
                StepAction::Copy(INSTALL_CLAUDE.into()),
            ],
        ),
        Report::Found { .. } | Report::TooOld { .. } => (
            StepStatus::Done(found(report)),
            tr!("workbench-chat-setup-step-claude-detail"),
            None,
            Vec::new(),
        ),
    };
    SetupStep {
        id: CLAUDE_STEP.into(),
        title: tr!("workbench-chat-setup-step-claude"),
        detail,
        status,
        command,
        actions,
    }
}

/// Step 2: the ACP adapter, found or to install (or update).
fn adapter_step(report: &Report) -> SetupStep {
    let install = || {
        vec![
            StepAction::Copy(INSTALL_ADAPTER.into()),
            StepAction::OpenTerminal(INSTALL_ADAPTER.into()),
        ]
    };
    let (status, detail, command, actions) = match report {
        Report::Found { .. } => (
            StepStatus::Done(found(report)),
            tr!("workbench-chat-setup-step-adapter-detail"),
            None,
            Vec::new(),
        ),
        Report::Missing { configured: true } => (
            StepStatus::ToDo,
            tr!("workbench-chat-setup-adapter-configured"),
            Some(INSTALL_ADAPTER.into()),
            install(),
        ),
        Report::Missing { configured: false } => (
            StepStatus::ToDo,
            tr!("workbench-chat-setup-step-adapter-missing"),
            Some(INSTALL_ADAPTER.into()),
            install(),
        ),
        Report::TooOld { version, floor, .. } => (
            StepStatus::ToDo,
            tr!(
                "workbench-chat-setup-adapter-too-old",
                version = dotted(*version),
                floor = dotted(*floor)
            ),
            Some(INSTALL_ADAPTER.into()),
            install(),
        ),
    };
    SetupStep {
        id: ADAPTER_STEP.into(),
        title: tr!("workbench-chat-setup-step-adapter"),
        detail,
        status,
        command,
        actions,
    }
}

/// Step 3: logging in to Claude Code, which can't be known before a
/// session: "if you haven't".
pub(crate) fn login_step() -> SetupStep {
    SetupStep {
        id: LOGIN_STEP.into(),
        title: tr!("workbench-chat-setup-step-login"),
        detail: tr!("workbench-chat-setup-step-login-detail"),
        status: StepStatus::Unknown,
        command: Some(LOG_IN.into()),
        actions: vec![StepAction::OpenTerminal(LOG_IN.into())],
    }
}

/// Where a found program is, and its version.
fn found(report: &Report) -> Option<SharedString> {
    let (path, version) = match report {
        Report::Found { path, version, .. } => (path, *version),
        Report::TooOld { path, version, .. } => (path, Some(*version)),
        Report::Missing { .. } => return None,
    };
    Some(tr!(
        "workbench-chat-setup-step-found",
        path = path.display().to_string(),
        version = shown_version(version)
    ))
}

/// Shows the login step under `view`'s state in place of the send while
/// that's the panel's Not logged in, and takes it away after.
pub(crate) fn show_block_step(view: &Entity<ChatView>, cx: &mut App) {
    let step = {
        let view = view.read(cx);
        // Each keystroke notifies the view: nothing to look up then.
        if view.send_blocked().is_none() && view.block_step().is_none() {
            return;
        }
        // The panel shows its states as their text, nothing more: it's
        // known by that.
        let not_logged_in = (view.send_blocked())
            .is_some_and(|(text, _)| text == tr!("workbench-chat-agent-not-logged-in").as_ref());
        let step = not_logged_in.then(login_step);
        if view.block_step() == step.as_ref() {
            return;
        }
        step
    };
    view.update(cx, |view, cx| view.set_block_step(step, cx));
}

/// Does what a step's button asks: copies, opens the page, or opens a
/// terminal with the command typed in. Retry is the chooser's.
pub(crate) fn act(
    event: &StepEvent,
    workbench: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) {
    match event {
        StepEvent::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text.to_string())),
        StepEvent::OpenUrl(url) => cx.open_url(url),
        StepEvent::OpenTerminal(command) => open_terminal(command, workbench, window, cx),
        StepEvent::Retry => {}
    }
}

/// The directory Open Terminal starts in: the user's home, never the
/// folder.
fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|home| home.is_dir())
}

/// Starts a session of the workbench's terminal in the home directory
/// ([`TerminalPanel::add_shell_in`]: home wins over a profile's own folder),
/// queues `command` into that session, and only it, with any line break
/// taken out, and shows the terminal. The session writes it as its shell
/// starts (its first layout), before anything the user types or pastes
/// there ([`TerminalView::queue_input`]), and it runs only when the user
/// presses Return. Another Open Terminal, or a session started meanwhile,
/// never changes where.
///
/// [`TerminalPanel::add_shell_in`]: crate::TerminalPanel::add_shell_in
/// [`TerminalView::queue_input`]: fe_terminal_view::TerminalView::queue_input
fn open_terminal(command: &str, workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    let Some(home) = home() else {
        log::warn!("Open Terminal: no home directory to start in");
        return;
    };
    let panel = workbench.read(cx).terminal().clone();
    let Some(view) = panel.update(cx, |panel, cx| panel.add_shell_in(&home, window, cx)) else {
        log::warn!("Open Terminal: no session can start here");
        return;
    };
    let typed: Vec<u8> = (command.bytes())
        .filter(|byte| !matches!(byte, b'\r' | b'\n'))
        .collect();
    view.update(cx, |view, _| view.queue_input(typed));
    workbench.update(cx, |workbench, cx| workbench.show_terminal_dock(window, cx));
}

#[cfg(test)]
#[path = "chat_setup_tests.rs"]
mod tests;
