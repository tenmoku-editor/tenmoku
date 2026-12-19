//! A window opened with the AI features off (`[experimental] ai`,
//! [`crate::ai_features`]) has no Chat or Agents panel, its rail none of
//! them, its palette none of their commands, and a key or command for one
//! shows that the AI features are off. It's a local window all the same:
//! not remote, its bookmarks kept. A local window with them on is as it was.

use fe_editor::lane::LaneEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln_shell::StatusSide;

use super::remote_no_ai::{opened, palette_ids};
use super::{draw, rail, run_command, toasts};
use crate::{
    DockPanel, Workbench,
    dock::DockOp,
    lanes::{Tally, chat_lane},
    status_bar::StatusItem,
};

/// The notice a window with the AI features off shows for the AI's panels.
const NOTICE: &str =
    "AI features are off: turn on experimental.ai in Settings, then restart Tenmoku";

/// The AI's palette commands an AI-off window hides.
const AI_COMMANDS: [&str; 5] = [
    "chat.open",
    "chat.ask_about_selection",
    "chat.set_api_key",
    "chat.clear_api_key",
    "agent.show_panel",
];

/// [`opened`], a local window, with the AI features off for the run.
pub(super) fn opened_ai_off(
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext, tempfile::TempDir) {
    cx.update(|cx| crate::set_ai_features(cx, false));
    opened(cx, false)
}

/// The dock ops the window has done.
fn ops(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<DockOp> {
    workbench.read_with(cx, |workbench, cx| workbench.dock().read(cx).ops().to_vec())
}

/// Whether the dock has its chat and its Agents panel.
fn panels(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, bool) {
    workbench.read_with(cx, |workbench, cx| {
        let dock = workbench.dock().read(cx);
        (dock.chat().is_some(), dock.agents().is_some())
    })
}

/// Whether the focused element's key context stack has the `ai` flag.
fn ai_flag(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        (window.context_stack().iter()).any(|context| context.contains(crate::AI_CONTEXT))
    })
}

#[gpui::test]
fn an_ai_off_window_has_no_chat_or_agents_panel(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened_ai_off(cx);
    assert_eq!(panels(&workbench, cx), (false, false));
    let rail = rail(&workbench, cx);
    for panel in [DockPanel::Agents, DockPanel::Chat, DockPanel::AiChanges] {
        assert!(!rail.contains(&panel.id()), "{panel:?} in {rail:?}");
    }
    // The rest stay.
    assert!(rail.contains(&DockPanel::Explorer.id()), "{rail:?}");
}

#[gpui::test]
fn an_ai_off_window_is_not_remote_and_keeps_bookmarks(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened_ai_off(cx);
    let (remote, bookmarks) = workbench.read_with(cx, |workbench, cx| {
        let dock = workbench.dock().read(cx);
        (workbench.is_remote(cx), dock.bookmarks().is_some())
    });
    assert!(!remote);
    assert!(bookmarks, "the Explorer keeps its Bookmarks view");
}

#[gpui::test]
fn an_ai_off_palette_lists_no_chat_or_agent_commands(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened_ai_off(cx);
    assert!(!ai_flag(cx));
    let ids = palette_ids(&workbench, cx);
    let listed: Vec<_> = (AI_COMMANDS.iter())
        .filter(|id| ids.iter().any(|listed| listed == *id))
        .collect();
    assert!(listed.is_empty(), "listed: {listed:?}");
    assert!(ids.iter().any(|id| id == "dock.show_project"), "{ids:?}");
}

#[gpui::test]
fn chat_and_agent_show_ops_say_ai_is_off(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened_ai_off(cx);
    for id in ["chat.open", "agent.show_panel"] {
        run_command(id, cx);
        assert_eq!(toasts(&workbench, cx), [NOTICE], "{id}");
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
        layer.update(cx, |layer, cx| layer.dismiss_all(cx));
        draw(cx);
    }
    let ops = ops(&workbench, cx);
    assert!(!ops.contains(&DockOp::ShowChat), "{ops:?}");
    assert!(!ops.contains(&DockOp::ShowAgents), "{ops:?}");
    assert_eq!(panels(&workbench, cx), (false, false));
}

#[gpui::test]
fn an_ai_off_window_has_no_agents_status_item(cx: &mut TestAppContext) {
    let (workbench, cx, _dir) = opened_ai_off(cx);
    workbench.update(cx, |workbench, cx| {
        workbench.lanes.update(cx, |store, cx| {
            store.turn(chat_lane(), LaneEvent::TurnStarted, Tally::default());
            cx.notify();
        });
    });
    draw(cx);
    let working = workbench.read_with(cx, |workbench, cx| {
        workbench.lanes.read(cx).counts().working
    });
    assert_eq!(working, 1, "a lane is Working");
    let left = workbench.read_with(cx, |workbench, cx| {
        workbench.status_bar().read(cx).drawn(StatusSide::Left)
    });
    assert!(
        !left.iter().any(|(id, _)| id == StatusItem::AGENTS),
        "{left:?}"
    );
}

#[gpui::test]
fn an_ai_on_local_window_is_as_today(cx: &mut TestAppContext) {
    cx.update(|cx| crate::set_ai_features(cx, true));
    let (workbench, cx, _dir) = opened(cx, false);
    assert_eq!(panels(&workbench, cx), (true, true));
    let rail = rail(&workbench, cx);
    for panel in [DockPanel::Agents, DockPanel::Chat] {
        assert!(rail.contains(&panel.id()), "{panel:?} not in {rail:?}");
    }
    assert!(ai_flag(cx), "the root's key context has the `ai` flag");
    let ids = palette_ids(&workbench, cx);
    for id in AI_COMMANDS {
        assert!(ids.iter().any(|listed| listed == id), "{id} not in {ids:?}");
    }
}
