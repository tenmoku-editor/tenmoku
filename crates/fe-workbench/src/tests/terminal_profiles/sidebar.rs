//! A session asked for in the terminal belongs to the terminal that shows:
//! with it in the sidebar, another tool window replacing it drops what
//! waits for detection or for a profile's folder, as the bottom panel's
//! hiding does.

use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln_shell::{DockView as _, PanelId};

use super::{dev, draw, opened, run, run_with, set_settings, started, undetected};
use crate::{
    Workbench,
    terminal_panel::{TERMINAL, terminal_tabs_tests::terminal},
};
use fe_config::TerminalSettings;

/// Shows another tool window of the sidebar in the terminal's place.
fn show_another_tool(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> PanelId {
    let other = workbench.read_with(cx, |workbench, cx| {
        let ids = workbench.dock().read(cx).state().panel_ids();
        ids.into_iter().find(|id| *id != TERMINAL)
    });
    assert!(other.is_some(), "another tool window in the sidebar");
    let other = other.unwrap_or(TERMINAL);
    workbench.update_in(cx, |workbench, window, cx| {
        (workbench.dock().clone()).update(cx, |dock, cx| dock.show_tool(other, window, cx))
    });
    draw(cx);
    let shown = workbench.read_with(cx, |w, cx| w.tool_shown(TERMINAL, cx));
    assert!(!shown, "{other:?} replaced the terminal");
    other
}

fn show_terminal(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    workbench.update_in(cx, |workbench, window, cx| {
        (workbench.dock().clone()).update(cx, |dock, cx| dock.show_tool(TERMINAL, window, cx))
    });
    draw(cx);
}

fn terminal_in_sidebar(_workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    run("terminal.toggle", cx);
    run("dock.move_tool_window_to_sidebar", cx);
    let in_sidebar = _workbench.read_with(cx, |workbench, cx| {
        workbench.place_of(TERMINAL, cx) == crate::dock::Place::Sidebar
    });
    assert!(in_sidebar, "the terminal moved to the sidebar");
}

#[gpui::test]
fn showing_another_tool_in_the_sidebar_drops_the_session_waiting_for_detection(
    cx: &mut TestAppContext,
) {
    let (workbench, cx, _dir) = undetected(cx);
    terminal_in_sidebar(&workbench, cx);
    run_with(
        "terminal.new_with_profile",
        serde_json::json!({ "profile": "Ubuntu" }),
        cx,
    );
    show_another_tool(&workbench, cx);
    show_terminal(&workbench, cx);
    super::all_found(&workbench, cx);
    let started = started(&workbench, cx);
    assert_eq!(
        started.len(),
        1,
        "only the shell the toggle started: {started:?}"
    );
    assert_eq!(started[0].shell, None, "the shell, not Ubuntu");
}

#[gpui::test]
fn a_folder_look_landing_after_the_sidebar_switched_away_starts_nothing(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = opened(cx);
    let own = dir.path().join("work");
    std::fs::create_dir(&own).unwrap();
    set_settings(
        &workbench,
        TerminalSettings {
            profiles: vec![dev(&own)],
            ..TerminalSettings::default()
        },
        cx,
    );
    terminal_in_sidebar(&workbench, cx);
    let before = started(&workbench, cx).len();
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.new_terminal_with_profile(Some("Dev".to_owned()), window, cx)
    });
    show_another_tool(&workbench, cx);
    cx.executor().run_until_parked();
    cx.executor()
        .advance_clock(fe_terminal_view::profiles::FILE_TIMEOUT * 2);
    cx.executor().run_until_parked();
    assert_eq!(started(&workbench, cx).len(), before, "nothing started");
    let _ = terminal(&workbench, cx);
}

/// As above for the bottom panel: its terminal hidden while a profile's
/// folder is looked at, the look landing starts nothing.
#[gpui::test]
fn a_folder_look_landing_after_the_bottom_panel_hid_starts_nothing(cx: &mut TestAppContext) {
    let (workbench, cx, dir) = opened(cx);
    let own = dir.path().join("work");
    assert!(std::fs::create_dir(&own).is_ok());
    set_settings(
        &workbench,
        TerminalSettings {
            profiles: vec![dev(&own)],
            ..TerminalSettings::default()
        },
        cx,
    );
    run("terminal.toggle", cx);
    let before = started(&workbench, cx).len();
    workbench.update_in(cx, |workbench, window, cx| {
        workbench.new_terminal_with_profile(Some("Dev".to_owned()), window, cx)
    });
    let bottom = workbench.read_with(cx, |workbench, _| workbench.terminal_dock().clone());
    // Hidden with no notice, so the dock's observer doesn't drop the
    // request: only the look's completion can tell it's hidden.
    bottom.update(cx, |dock, _| dock.dock_mut().set_visible(false));
    assert!(!workbench.read_with(cx, |workbench, cx| workbench.tool_shown(TERMINAL, cx)));
    assert!(terminal(&workbench, cx).read_with(cx, |panel, _| panel.has_waiting()));
    // Let the look land: it answers on a thread of its own.
    let landed = |cx: &mut VisualTestContext| {
        !terminal(&workbench, cx).read_with(cx, |panel, _| panel.has_waiting())
    };
    for _ in 0..1000 {
        cx.executor().run_until_parked();
        if landed(cx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(landed(cx), "the look completed");
    assert_eq!(started(&workbench, cx).len(), before, "nothing started");
}
