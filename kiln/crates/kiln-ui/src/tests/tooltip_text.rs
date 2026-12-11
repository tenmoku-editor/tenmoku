// SPDX-License-Identifier: Apache-2.0

//! [`tooltip_text`] and [`tooltip_with_shortcut`]: the builders `.tooltip(…)`
//! takes, with no theme to pass.

use std::{cell::RefCell, rc::Rc};

use gpui::{AnyView, App, TestAppContext, Window};

use crate::{Tooltip, tooltip_text, tooltip_with_live_shortcut, tooltip_with_shortcut};

/// What the tooltip `build` makes says, read in a fresh window.
fn shown(build: impl Fn(&mut Window, &mut App) -> AnyView, cx: &mut TestAppContext) -> String {
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let tooltip = build(window, cx).downcast::<Tooltip>().expect("a Tooltip");
        tooltip.read(cx).text()
    })
}

#[gpui::test]
fn tooltip_text_builds_a_tooltip_with_no_shortcut(cx: &mut TestAppContext) {
    assert_eq!(shown(tooltip_text("Search"), cx), "Search");
}

#[gpui::test]
fn tooltip_with_shortcut_shows_the_label_then_the_key(cx: &mut TestAppContext) {
    assert_eq!(
        shown(tooltip_with_shortcut("Search", Some("⇧⌘F")), cx),
        "Search ⇧⌘F"
    );
    assert_eq!(
        shown(tooltip_with_shortcut("Search", None::<&str>), cx),
        "Search"
    );
}

/// Builds with no `UiTheme` made or installed: the tooltip reads its
/// colours from the app as it draws.
#[gpui::test]
fn no_theme_argument_is_needed(cx: &mut TestAppContext) {
    let build = tooltip_text(String::from("Stage all"));
    assert_eq!(shown(&build, cx), "Stage all");
    assert_eq!(shown(build, cx), "Stage all", "builds again on each show");
}

#[gpui::test]
fn live_shortcut_is_read_when_the_tooltip_shows(cx: &mut TestAppContext) {
    let key = Rc::new(RefCell::new("⇧⌘F"));
    let read = key.clone();
    let build = tooltip_with_live_shortcut("Search", move |_| Some(*read.borrow()), |_| {});
    *key.borrow_mut() = "⌘K";
    assert_eq!(shown(build, cx), "Search ⌘K");
}

#[gpui::test]
fn live_shortcut_reports_the_shown_text(cx: &mut TestAppContext) {
    let seen = Rc::new(RefCell::new(None));
    let record = seen.clone();
    let build = tooltip_with_live_shortcut(
        "Search",
        |_| Some("⇧⌘F"),
        move |text| *record.borrow_mut() = Some(text),
    );
    assert_eq!(shown(build, cx), "Search ⇧⌘F");
    assert_eq!(seen.borrow().as_deref(), Some("Search ⇧⌘F"));
}

#[gpui::test]
fn live_shortcut_without_a_key_shows_the_label(cx: &mut TestAppContext) {
    let build = tooltip_with_live_shortcut("Search", |_| None::<&str>, |_| {});
    assert_eq!(shown(build, cx), "Search");
}
