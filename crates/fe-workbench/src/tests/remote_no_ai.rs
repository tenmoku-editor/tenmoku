//! A remote window offers no AI chat or agents (T2058, remote 5d; D § 10 of
//! docs/decisions/j8wvgszah0-remote-development.md): its dock has no Agents
//! or Chat panel and its rail none of them nor AI Changes, the palette hides
//! their commands, and a key or command for one shows a notice and opens
//! nothing. A local window keeps them all.
//!
//! The remote window is a workbench given a remote location over this
//! machine's hosts: no connection is made.

use std::path::Path;

use fe_buffer::Buffer;
use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln_shell::{
    Picker,
    command_palette::{COMMAND_PALETTE, CommandPalette},
};

use super::{draw, rail, toasts};
use crate::{DockPanel, Launch, Workbench, dock::DockOp};

/// The notice a remote window shows for the AI's panels.
const NOTICE: &str = "AI chat and agents aren't available in remote windows yet";

/// The AI's palette commands a remote window hides: the chat's and the
/// Agents panel's (`chat.new` is the chat panel's, which it hasn't).
const AI_COMMANDS: [&str; 3] = ["chat.open", "chat.ask_about_selection", "agent.show_panel"];

/// A workbench showing `a.rs` from a temporary folder, at that folder as an
/// ssh location if `remote`, else as a local one, through this machine's
/// hosts, in an active headless window with its editor focused.
pub(super) fn opened(
    cx: &mut TestAppContext,
    remote: bool,
) -> (Entity<Workbench>, &mut VisualTestContext, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let path = root.join("a.rs");
    std::fs::write(&path, "fn a() {}\n").unwrap();
    let location = match remote {
        true => ssh(&root),
        false => ProjectLocation::Local(root.clone()),
    };
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let launch = Launch {
        root: Some(root),
        file: Some((path, Some(Buffer::new("fn a() {}\n").into()))),
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        let hosts = crate::local_hosts();
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        let editor = workbench.read(cx).active_editor(cx).cloned().unwrap();
        window.focus(&editor.focus_handle(cx), cx);
    });
    draw(cx);
    (workbench, cx, dir)
}

/// `root` on the ssh host `neon`.
fn ssh(root: &Path) -> ProjectLocation {
    // The path part is POSIX: on Windows `/C:/Users/...`, not `C:\Users\...`.
    let root = root.to_string_lossy().replace('\\', "/");
    let root = if root.starts_with('/') {
        root
    } else {
        format!("/{root}")
    };
    ProjectLocation::parse(&format!("ssh://neon{root}")).unwrap()
}

/// The ids of the commands the palette lists, opened where focus is.
pub(super) fn palette_ids(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    cx.simulate_keystrokes("cmd-shift-p");
    draw(cx);
    let picker: Entity<Picker<CommandPalette>> = workbench.read_with(cx, |workbench, cx| {
        let layer = workbench.shell().read(cx).modals().read(cx);
        assert_eq!(layer.modal(), Some(COMMAND_PALETTE), "the palette shows");
        layer.modal_view().unwrap().clone().downcast().unwrap()
    });
    picker.read_with(cx, |picker, _| {
        (picker.delegate.matches().iter())
            .map(|entry| entry.id.as_str().to_owned())
            .collect()
    })
}

/// Runs command `id` in the workbench, as a key bound to it would.
fn run(id: &str, cx: &mut VisualTestContext) {
    let context = ContextStack::new().with(ContextFrame::new("workbench"));
    let run = RunCommand(Invocation::of(id).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

/// The dock ops the window has done.
fn ops(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<DockOp> {
    workbench.read_with(cx, |workbench, cx| workbench.dock().read(cx).ops().to_vec())
}

#[gpui::test]
fn a_remote_windows_dock_has_no_agents_or_chat_panel(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    let (chat, agents) = workbench.read_with(cx, |workbench, cx| {
        let dock = workbench.dock().read(cx);
        (dock.chat().is_some(), dock.agents().is_some())
    });
    assert!(!chat && !agents, "chat {chat}, agents {agents}");
    let rail = rail(&workbench, cx);
    for panel in [DockPanel::Agents, DockPanel::Chat] {
        assert!(!rail.contains(&panel.id()), "{panel:?} in {rail:?}");
    }
}

#[gpui::test]
fn ai_changes_never_joins_a_remote_windows_rail(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    // As a changeset shown would make it.
    workbench.update(cx, |workbench, cx| {
        workbench.ai_changes_panel(cx);
    });
    draw(cx);
    let registered = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).ai_changes().is_some()
    });
    assert!(!registered);
    let rail = rail(&workbench, cx);
    assert!(!rail.contains(&DockPanel::AiChanges.id()), "{rail:?}");
}

#[gpui::test]
fn a_remote_windows_palette_hides_the_ai_commands(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    let ids = palette_ids(&workbench, cx);
    let listed: Vec<_> = AI_COMMANDS
        .iter()
        .filter(|id| ids.iter().any(|listed| listed == *id))
        .collect();
    assert!(listed.is_empty(), "listed: {listed:?}");
    // The palette still lists the rest.
    assert!(ids.iter().any(|id| id == "dock.show_project"), "{ids:?}");
}

#[gpui::test]
fn the_chat_key_in_a_remote_window_shows_the_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    // The keymap in these tests is macOS's on every platform, so the chat
    // key is its `ctrl-cmd-i` here too.
    cx.simulate_keystrokes("ctrl-cmd-i");
    draw(cx);
    assert_eq!(toasts(&workbench, cx), [NOTICE]);
    assert!(!ops(&workbench, cx).contains(&DockOp::ShowChat));
    let chat = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).chat().is_some()
    });
    assert!(!chat);
}

#[gpui::test]
fn show_agents_in_a_remote_window_shows_the_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    let shown = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        workbench.read_with(cx, |workbench, cx| {
            let dock = workbench.dock().read(cx);
            (dock.is_visible(), dock.active())
        })
    };
    let before = shown(&workbench, cx);
    run("agent.show_panel", cx);
    assert_eq!(toasts(&workbench, cx), [NOTICE]);
    assert!(!ops(&workbench, cx).contains(&DockOp::ShowAgents));
    assert_eq!(shown(&workbench, cx), before, "the dock is as it was");
}

#[gpui::test]
fn show_ai_changes_in_a_remote_window_shows_the_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    run("ai.show_changes", cx);
    assert_eq!(toasts(&workbench, cx), [NOTICE]);
    assert!(!ops(&workbench, cx).contains(&DockOp::ShowAiChanges));
}

#[gpui::test]
fn new_chat_in_a_remote_window_shows_the_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    run("chat.new", cx);
    assert_eq!(toasts(&workbench, cx), [NOTICE]);
    assert!(!ops(&workbench, cx).contains(&DockOp::ShowChat));
    let chat = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).chat().is_some()
    });
    assert!(!chat);
}

#[gpui::test]
fn new_chat_outside_the_chat_in_a_local_window_shows_no_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, false);
    run("chat.new", cx);
    assert!(toasts(&workbench, cx).is_empty());
}

#[gpui::test]
fn ask_about_selection_in_a_remote_window_shows_the_notice(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, true);
    run("chat.ask_about_selection", cx);
    assert_eq!(toasts(&workbench, cx), [NOTICE]);
    assert!(!ops(&workbench, cx).contains(&DockOp::ShowChat));
}

#[gpui::test]
fn a_local_window_keeps_the_ai_panels_and_commands(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened(cx, false);
    let rail = rail(&workbench, cx);
    for panel in [DockPanel::Agents, DockPanel::Chat] {
        assert!(rail.contains(&panel.id()), "{panel:?} not in {rail:?}");
    }
    let ids = palette_ids(&workbench, cx);
    for id in AI_COMMANDS {
        assert!(ids.iter().any(|listed| listed == id), "{id} not in {ids:?}");
    }
}
