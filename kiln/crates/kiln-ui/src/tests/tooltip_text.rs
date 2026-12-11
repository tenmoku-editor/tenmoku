// SPDX-License-Identifier: Apache-2.0

//! [`tooltip_text`] and [`tooltip_with_shortcut`]: the builders `.tooltip(…)`
//! takes, with no theme to pass.

use gpui::{AnyView, App, TestAppContext, Window};

use crate::{Tooltip, tooltip_text, tooltip_with_shortcut};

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
