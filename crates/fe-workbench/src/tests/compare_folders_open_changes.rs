//! Open Changes in a folder compare's section header menu (T2533): it opens
//! the pair as a two-file compare whose right side edits the right folder's
//! file. A commit's headers offer no menu. Also Refresh measuring the rows'
//! widths again (T2532 review F1).

use std::sync::Arc;

use fe_git::{LogScope, Repo};
use fe_gpui::DiffView;
use gpui::{
    AppContext as _, Entity, Focusable as _, Modifiers, MouseButton, ScrollDelta, ScrollWheelEvent,
    TestAppContext, VisualTestContext, WeakEntity, point, px,
};
use kiln_shell::PaneItem as _;

use super::compare_folders::{active_view, folders, open_folders, settle, workbench, write};
use super::{committed_repo, draw, git, open_file};
use crate::{
    Workbench,
    workbench::{
        git_commands::git_log::{commit_diff::CommitDiff, commit_diff_view::CommitDiffView},
        git_diff::git_diff_tests::sides,
    },
};

const MENU: &str = "commit-diff-menu-panel";

/// Right clicks section `section`'s header.
fn right_click_header(section: usize, cx: &mut VisualTestContext) {
    let selector: &'static str = format!("commit-diff-header:{section}").leak();
    let header = cx.debug_bounds(selector).expect("the header is drawn");
    cx.simulate_mouse_down(header.center(), MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(header.center(), MouseButton::Right, Modifiers::none());
    draw(cx);
}

fn active_diff(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<Entity<DiffView>> {
    workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        pane.active_item()?.downcast_ref::<DiffView>().cloned()
    })
}

fn view_focused(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| view.focus_handle(cx).is_focused(window))
}

#[gpui::test]
fn open_changes_opens_the_pair(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    let (workbench, cx) = workbench(cx, &root);
    open_folders(&workbench, &left, &right, cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");

    // Escape closes the menu, focus back on the tab.
    right_click_header(0, cx);
    assert!(cx.debug_bounds(MENU).is_some(), "the menu is open");
    assert!(!view_focused(&view, cx), "the menu has focus");
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.debug_bounds(MENU).is_none());
    assert!(view_focused(&view, cx));

    // only_l.txt has no pair: its item can't be chosen.
    right_click_header(2, cx);
    cx.simulate_keystrokes("down enter");
    settle(cx);
    assert!(cx.debug_bounds(MENU).is_some(), "nothing to choose");
    assert_eq!(active_diff(&workbench, cx), None);
    cx.simulate_keystrokes("escape");
    draw(cx);

    right_click_header(0, cx);
    cx.simulate_keystrokes("down enter");
    settle(cx);

    let diff = active_diff(&workbench, cx).expect("the two-file compare is shown");
    let title = diff.read_with(cx, |diff, cx| diff.tab_title(cx).to_string());
    assert!(title.starts_with("changed.txt ("), "{title}");
    let [_, editor] = sides(&diff, cx);
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.simulate_input("typed ");
    draw(cx);
    let buffer = open_file(&workbench, &right.join("changed.txt"), cx);
    let text = buffer.read_with(cx, |editor, _| editor.model().buffer().text().to_string());
    assert_eq!(text, "typed after, and longer\n");
}

#[gpui::test]
fn a_commit_has_no_open_changes(cx: &mut TestAppContext) {
    let dir = committed_repo(&[("a.txt", "before\n")]);
    write(&dir.path().join("a.txt"), b"after\n");
    git(dir.path(), &["commit", "-q", "-a", "-m", "change"]);
    cx.update(fe_gpui::init);
    let repo = Arc::new(Repo::discover(dir.path()).unwrap().unwrap());
    let head = repo.log(LogScope::Head, 0, 1).unwrap().remove(0);
    let (_view, cx) = cx.add_window_view(move |_, cx| {
        let diff = cx.new(|cx| CommitDiff::new(repo, head, cx));
        CommitDiffView::new(WeakEntity::new_invalid(), diff, cx)
    });
    settle(cx);

    right_click_header(0, cx);

    assert!(cx.debug_bounds(MENU).is_none());
}

/// Scrolls the first section's rows as far right as they go.
fn scroll_to_end(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) {
    let list = view.read_with(cx, |view, _| view.list_bounds());
    let seen = view.read_with(cx, |view, _| view.seen());
    let row = *(seen.borrow().room.keys()).next().expect("a pair is drawn");
    let header = view.read_with(cx, |view, _| view.header_row(0).expect("a section"));
    let selector: &'static str = format!("commit-diff-header:{}", 0).leak();
    let header_bounds = cx.debug_bounds(selector).expect("the header is drawn");
    let y = header_bounds.center().y + header_bounds.size.height * (row.0 - header) as f32;
    cx.simulate_event(ScrollWheelEvent {
        position: point(list.center().x, y),
        delta: ScrollDelta::Pixels(point(px(-1_000_000.), px(0.))),
        ..Default::default()
    });
    draw(cx);
}

/// The room past the end of the right side's text in its clip, the first
/// pair drawn: negative where it's cut off.
fn right_room(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> gpui::Pixels {
    let seen = view.read_with(cx, |view, _| view.seen());
    let seen = seen.borrow();
    let room = seen.room.iter().find(|((_, side), _)| *side == 1);
    *room.expect("a right side is drawn").1
}

#[gpui::test]
fn refresh_measures_the_new_lines(cx: &mut TestAppContext) {
    let (_dir, root, left, right) = folders();
    write(&right.join("changed.txt"), "x".repeat(300).as_bytes());
    let (workbench, cx) = workbench(cx, &root);
    open_folders(&workbench, &left, &right, cx);
    let view = active_view(&workbench, cx).expect("the folder compare is shown");
    scroll_to_end(&view, cx);
    assert!(right_room(&view, cx) >= px(0.), "the first end is reached");

    write(&right.join("changed.txt"), "x".repeat(900).as_bytes());
    let refresh = cx.debug_bounds("icon-button:commit-diff-refresh");
    let refresh = refresh.expect("Refresh is drawn");
    cx.simulate_click(refresh.center(), Modifiers::none());
    settle(cx);
    scroll_to_end(&view, cx);

    assert!(right_room(&view, cx) >= px(0.), "the new end is reached");
}
