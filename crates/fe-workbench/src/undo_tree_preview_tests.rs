//! The Undo Tree panel's preview: the selected state's diff against the
//! current text, under the list.

use fe_buffer::{Buffer, Origin};
use fe_test_support::draw;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::undo_tree_panel_tests::{change, edit, panel, run, undo, window};
use super::{PREVIEW_ROWS, UndoTreePanel};
use crate::{Workbench, workbench::git_commands::git_log::commit_diff::LOADING};

/// The panel shown over `a.txt` after `history`.
fn shown_panel(
    workbench: &Entity<Workbench>,
    history: impl FnOnce(&mut Buffer),
    cx: &mut VisualTestContext,
) -> Entity<UndoTreePanel> {
    change(workbench, cx, history);
    run("undo_tree.show", cx);
    panel(workbench, cx)
}

/// Selects row `ix` as a click would, leaving its background work to do.
fn select(panel: &Entity<UndoTreePanel>, ix: usize, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        let list = panel.read(cx).list.clone();
        list.update(cx, |list, cx| list.select(ix, cx));
    });
}

fn preview(panel: &Entity<UndoTreePanel>, cx: &mut VisualTestContext) -> Vec<String> {
    panel.read_with(cx, |panel, _| panel.preview())
}

/// [`preview`] once the background work is done and drawn.
fn landed(panel: &Entity<UndoTreePanel>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.run_until_parked();
    draw(cx);
    preview(panel, cx)
}

#[gpui::test]
fn preview_diffs_the_selected_state(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    // Rows: 2 ("b\na\none\n", current), 1 ("a\none\n"), Original.
    let panel = shown_panel(
        &workbench,
        |buffer| {
            edit(buffer, 0, "a\n");
            edit(buffer, 0, "b\n");
        },
        cx,
    );
    // Nothing selected, nothing previewed.
    assert_eq!(preview(&panel, cx), [""; 0]);
    assert!(cx.debug_bounds("undo-tree-preview").is_none());

    select(&panel, 0, cx);
    assert_eq!(preview(&panel, cx), ["Current state"]);

    // Off the main thread: nothing yet as the selection lands.
    select(&panel, 1, cx);
    assert_eq!(preview(&panel, cx), [LOADING]);
    assert_eq!(landed(&panel, cx), ["−b", " a", " one"]);
    assert!(cx.debug_bounds("undo-tree-preview").is_some());

    // Moved before it lands, the first result is dropped.
    select(&panel, 0, cx);
    select(&panel, 1, cx);
    select(&panel, 2, cx);
    assert_eq!(preview(&panel, cx), [LOADING]);
    assert_eq!(landed(&panel, cx), ["−b", "−a", " one"]);
    select(&panel, 1, cx);
    select(&panel, 0, cx);
    assert_eq!(landed(&panel, cx), ["Current state"]);

    // An edit diffs the selected row's state again: row 1 is now 2.
    select(&panel, 1, cx);
    assert_eq!(landed(&panel, cx), ["−b", " a", " one"]);
    change(&workbench, cx, |buffer| edit(buffer, 0, "c\n"));
    draw(cx);
    assert_eq!(landed(&panel, cx), ["−c", " b", " a", " one"]);
    // And an undo makes it the current one.
    change(&workbench, cx, undo);
    draw(cx);
    assert_eq!(landed(&panel, cx), ["Current state"]);
}

#[gpui::test]
fn a_long_diff_ends_in_more_lines(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    // 1,204 rows against "one": 1,204 removed.
    let panel = shown_panel(
        &workbench,
        |buffer| edit(buffer, 0, &"x\n".repeat(PREVIEW_ROWS + 204)),
        cx,
    );
    select(&panel, 1, cx);
    let rows = landed(&panel, cx);
    assert_eq!(rows.len(), PREVIEW_ROWS + 1);
    assert_eq!(rows[PREVIEW_ROWS - 1], "−x");
    // The 204 removed past the cap, and "one".
    assert_eq!(rows[PREVIEW_ROWS], " … 205 more lines");
}

#[gpui::test]
fn a_conflicting_state_shows_its_message(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    // Another origin's edit inside the user's makes undoing it a conflict.
    let panel = shown_panel(
        &workbench,
        |buffer| {
            edit(buffer, 0, "abc");
            buffer.edit([(1..2, "Z")], Origin::Lsp).unwrap();
        },
        cx,
    );
    let error = cx.update(|_, cx| {
        let editor = workbench.read(cx).active_editor(cx).unwrap().read(cx);
        let buffer = editor.model().buffer();
        buffer.text_at(&Origin::User, 0).unwrap_err().to_string()
    });
    select(&panel, 1, cx);
    assert_eq!(landed(&panel, cx), [error]);
}
