//! How the branches menu looks (T2197): each action's icon, and the key
//! that runs its command, from the keymap as it is now; a branch's sync
//! arrows and upstream; and its groups, which fold, and still search.

use std::path::Path;

use fe_keymap::{Keymap, KeymapLayer};
use fe_ui::{Icon, Role};
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};

use super::{
    LATER, click_row, commit_file, draw, fixture, git, highlighted, keys, lines, move_remote, open,
    open_menu,
};
use crate::Workbench;

/// The action rows' titles and icons.
fn icons(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, Icon)> {
    workbench.read_with(cx, |workbench, cx| {
        let menu = workbench.branches_menu(cx).expect("the menu shows");
        menu.read(cx).action_icons()
    })
}

/// The key in the entry of the row shown as `line`.
fn shortcut(
    workbench: &Entity<Workbench>,
    line: &str,
    cx: &mut VisualTestContext,
) -> Option<String> {
    workbench.read_with(cx, |workbench, cx| {
        let menu = workbench.branches_menu(cx).expect("the menu shows");
        menu.read(cx).shortcut(line)
    })
}

/// A keymap of `user`'s bindings alone.
fn keymap(user: &str) -> Keymap {
    let (user, diagnostics) = KeymapLayer::parse(Path::new("keymap.toml"), user, None);
    assert_eq!(diagnostics, []);
    Keymap::from_layers([user.unwrap()])
}

/// The accessible description of the menu item labelled `label`.
fn described(label: &str, cx: &mut VisualTestContext) -> Option<String> {
    let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
    let node = (nodes.into_iter())
        .find(|node| node.role == Role::MenuItem && node.label.as_ref() == label);
    let node = node.unwrap_or_else(|| panic!("{label} is a menu item"));
    node.states.description.map(String::from)
}

fn bounds(selector: String, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let bounds = cx.debug_bounds(selector.clone().leak());
    bounds.unwrap_or_else(|| panic!("{selector} is drawn"))
}

fn row_bounds(ix: usize, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    bounds(format!("git-branches-row:{ix}"), cx)
}

fn index(workbench: &Entity<Workbench>, line: &str, cx: &mut VisualTestContext) -> usize {
    let lines = lines(workbench, cx);
    (lines.iter().position(|shown| shown == line)).unwrap_or_else(|| panic!("{line} in {lines:?}"))
}

#[gpui::test]
fn actions_draw_their_icons(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (workbench, cx) = open(cx, &fixture.work);
    open_menu(&workbench, cx);
    let icons = icons(&workbench, cx);
    let expected = [
        ("Update Project", Icon::ArrowDownLeft),
        ("Commit…", Icon::GitCommitVertical),
        ("Push", Icon::ArrowUpRight),
        ("Fetch", Icon::ArrowDownToDot),
        ("New Branch…", Icon::Plus),
        ("Checkout Tag or Revision…", Icon::Tag),
    ]
    .map(|(title, icon)| (title.to_owned(), icon));
    assert_eq!(icons, expected);
    let placeholder = kiln_l10n::text!("workbench-git-branches-search");
    assert_eq!(placeholder.to_string(), "Search branches and actions");
}

#[gpui::test]
fn a_key_bound_at_runtime_shows_in_its_action_row(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (workbench, cx) = open(cx, &fixture.work);
    open_menu(&workbench, cx);
    // The default keymap binds the four (T2199); the keymaps below, the
    // helper's own, don't.
    let shortcuts = |cx: &mut VisualTestContext| {
        ["Update Project", "Push", "Fetch", "New Branch…"]
            .map(|line| shortcut(&workbench, line, cx))
    };
    assert!(shortcuts(cx).iter().all(Option::is_some));

    // Bound, then bound to another key, while the menu shows: its row
    // shows it, right-aligned, its entry has it, and assistive technology
    // is told it; no other action has one in this keymap.
    for (keys, mac, other) in [
        ("alt-cmd-j", "⌥⌘J", "Alt+Super+J"),
        ("alt-cmd-k", "⌥⌘K", "Alt+Super+K"),
    ] {
        let user = format!(
            r#"
            [[bindings]]
            keys = "{keys}"
            command = "git.fetch"
            context = "workbench"
            "#
        );
        cx.update(|_, cx| fe_gpui::set_user_keymap(cx, keymap(&user)));
        draw(cx);
        let label = if cfg!(target_os = "macos") {
            mac
        } else {
            other
        };
        assert_eq!(shortcuts(cx), [None, None, Some(label.to_owned()), None]);
        assert_eq!(shortcut(&workbench, "Commit…", cx), None);
        assert_eq!(described("Fetch", cx).as_deref(), Some(label));
        let row = row_bounds(index(&workbench, "Fetch", cx), cx);
        let key = bounds("git-branches-key".to_owned(), cx);
        assert!(
            row.contains(&key.center()),
            "{key:?} in the Fetch row {row:?}"
        );
        assert!(
            key.right() >= row.right() - gpui::px(12.),
            "{key:?} right-aligned in {row:?}"
        );
    }

    // Unbound: gone from the row, its entry and its description.
    cx.update(|_, cx| fe_gpui::set_user_keymap(cx, keymap("")));
    draw(cx);
    assert_eq!(shortcuts(cx), [None, None, None, None]);
    assert_eq!(described("Fetch", cx), None);
    assert!(cx.debug_bounds("git-branches-key").is_none());
}

#[gpui::test]
fn a_branch_ahead_and_behind_draws_arrows_and_its_upstream(cx: &mut TestAppContext) {
    let fixture = fixture();
    let work = &fixture.work;
    commit_file(work, "ahead.txt", LATER);
    move_remote(&fixture, "behind.txt");
    git(work, &["fetch", "-q"]);
    let (workbench, cx) = open(cx, work);
    // The title bar's widget draws the same arrows.
    workbench.update(cx, |workbench, cx| workbench.set_title_bar(false, cx));
    draw(cx);
    open_menu(&workbench, cx);
    // Folding Recent leaves Local's main the only row with an upstream.
    click_row(index(&workbench, "# Recent", cx), cx);

    // Its accessible description keeps the counts' text.
    let main = index(&workbench, "  main * ↑1 ↓1", cx);
    let row = row_bounds(main, cx);
    let ahead = bounds("sync-ahead".to_owned(), cx);
    let behind = bounds("sync-behind".to_owned(), cx);
    let upstream = bounds("git-branches-upstream".to_owned(), cx);
    for drawn in [ahead, behind, upstream] {
        assert!(row.contains(&drawn.center()), "{drawn:?} in {row:?}");
    }
    assert!(ahead.right() <= behind.left(), "{ahead:?} {behind:?}");
    // The upstream after the summary, before the age and the chevron.
    assert!(upstream.left() > behind.right(), "{upstream:?}");
    assert!(upstream.size.width > gpui::px(0.), "{upstream:?}");
    let chevron = bounds(format!("git-branches-chevron:{main}"), cx);
    assert!(
        upstream.right() < chevron.left() - gpui::px(20.),
        "{upstream:?}"
    );
}

#[gpui::test]
fn groups_fold_and_search_finds_what_is_in_them(cx: &mut TestAppContext) {
    let fixture = fixture();
    let (workbench, cx) = open(cx, &fixture.work);
    open_menu(&workbench, cx);

    // A click on Local's title folds it, which stays highlighted.
    let local = index(&workbench, "# Local", cx);
    click_row(local, cx);
    let folded_local = [
        "-",
        "# Local",
        "-",
        "# Remote",
        "## origin",
        "  feat-remote",
        "  main",
    ];
    let shown = lines(&workbench, cx);
    assert_eq!(shown[local - 1..], folded_local, "{shown:?}");
    assert_eq!(highlighted(&workbench, cx).as_deref(), Some("# Local"));
    // Right unfolds it, Left folds it again.
    keys("right", cx);
    assert_eq!(lines(&workbench, cx), super::ALL);
    keys("left", cx);
    assert_eq!(lines(&workbench, cx)[local - 1..], folded_local);

    // A remote's name folds its branches; Remote's title, all of them.
    let origin = index(&workbench, "## origin", cx);
    click_row(origin, cx);
    assert_eq!(
        lines(&workbench, cx)[origin - 1..],
        ["# Remote", "## origin"]
    );
    keys("up enter", cx);
    assert_eq!(
        lines(&workbench, cx).last().map(String::as_str),
        Some("# Remote")
    );

    // Remembered when the menu opens again.
    keys("escape", cx);
    open_menu(&workbench, cx);
    let folded = lines(&workbench, cx);
    assert_eq!(folded[local - 1..], ["-", "# Local", "-", "# Remote"]);

    // What's typed shows in folded groups; Left there folds nothing.
    keys("b u g", cx);
    assert_eq!(lines(&workbench, cx), ["# Local", "  bugfix"]);
    keys("up left", cx);
    assert_eq!(highlighted(&workbench, cx).as_deref(), Some("# Local"));
    assert_eq!(lines(&workbench, cx), ["# Local", "  bugfix"]);
    keys("backspace backspace backspace", cx);
    assert_eq!(lines(&workbench, cx), folded);

    // Unfolded, back as they were, origin still folded under Remote.
    let remote = index(&workbench, "# Remote", cx);
    click_row(remote, cx);
    click_row(local, cx);
    let shown = lines(&workbench, cx);
    assert_eq!(shown[shown.len() - 2..], ["# Remote", "## origin"]);
    assert!(shown.contains(&"  bugfix".to_owned()), "{shown:?}");
}
