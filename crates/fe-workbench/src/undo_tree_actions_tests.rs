//! The Undo Tree panel's actions on a row: going to its state, restoring
//! it as an edit, and hiding the panel.

use fe_buffer::{Buffer, Origin};
use fe_gpui::{EditorView, set_vim_enabled};
use fe_test_support::draw;
use gpui::{Context, Entity, Keystroke, TestAppContext, VisualTestContext, Window};

use super::UndoTreePanel;
use super::undo_tree_panel_tests::{
    change, edit, editor, editor_focused, focus_editor, marks, panel, run, shown, undo, window,
};
use crate::{Workbench, workbench::toast::Level};

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

/// Presses `keys` and draws what they did, once their background work is
/// done.
fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    draw(cx);
}

/// Two branches from change 1: `ax` (2), undone, and `ab` (3), current.
fn branches(buffer: &mut Buffer) {
    edit(buffer, 0, "a");
    edit(buffer, 1, "x");
    undo(buffer);
    edit(buffer, 1, "b");
}

/// The panel shown, focused, over `a.txt` after `history`.
fn shown_panel(
    workbench: &Entity<Workbench>,
    history: impl FnOnce(&mut Buffer),
    cx: &mut VisualTestContext,
) -> Entity<UndoTreePanel> {
    change(workbench, cx, history);
    run("undo_tree.show", cx);
    panel(workbench, cx)
}

fn selected(panel: &Entity<UndoTreePanel>, cx: &mut VisualTestContext) -> Option<usize> {
    panel.read_with(cx, |panel, cx| panel.list.read(cx).selected())
}

#[gpui::test]
fn enter_goes_to_the_state(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let panel = shown_panel(&workbench, branches, cx);
    let editor = editor(&workbench, cx);
    assert_eq!(text(&editor, cx), "abone\n");

    // Rows: 3, 2, 1, Original.
    press("down down enter", cx);
    assert_eq!(text(&editor, cx), "axone\n");
    // No new node, and the mark has moved.
    let went = [
        (3, false, false),
        (2, false, true),
        (1, false, false),
        (0, false, false),
    ];
    assert_eq!(marks(&panel, cx), went);
    assert_eq!(selected(&panel, cx), Some(1));
    assert_eq!(shown(&workbench, cx), (true, true));

    focus_editor(&workbench, cx);
    press("cmd-z", cx);
    assert_eq!(text(&editor, cx), "aone\n");
    press("cmd-shift-z", cx);
    assert_eq!(text(&editor, cx), "axone\n");
    press("cmd-z cmd-z", cx);
    assert_eq!(text(&editor, cx), "one\n");
}

/// An Ai edit over the text typed in change 1.
fn conflicted(buffer: &mut Buffer) {
    edit(buffer, 0, "    typed");
    let ai = Origin::Ai {
        agent: "claude".into(),
        session: "s".into(),
    };
    buffer.edit([(5..7, "AI")], ai).unwrap();
}

/// The conflict a walk to the original text meets.
fn conflict(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| {
        let buffer = editor.model().buffer();
        buffer.text_at(&Origin::User, 0).unwrap_err().to_string()
    })
}

fn toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(Level, String)> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| (entry.toast.level, entry.toast.message.clone()))
            .collect()
    })
}

#[gpui::test]
fn a_conflicting_walk_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let panel = shown_panel(&workbench, conflicted, cx);
    let editor = editor(&workbench, cx);
    let before = (text(&editor, cx), marks(&panel, cx));

    // Original, the last row.
    press("end enter", cx);

    assert_eq!((text(&editor, cx), marks(&panel, cx)), before);
    let conflict = conflict(&editor, cx);
    assert_eq!(toasts(&workbench, cx), [(Level::Info, conflict)]);
}

#[gpui::test]
fn a_conflict_during_a_vim_insert_changes_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    cx.update(|_, cx| set_vim_enabled(cx, true));
    change(&workbench, cx, conflicted);
    draw(cx);
    press("o", cx);
    let editor = editor(&workbench, cx);
    run("undo_tree.show", cx);
    let panel = panel(&workbench, cx);
    let before = (text(&editor, cx), marks(&panel, cx));
    assert!(before.0.contains("\n    \n"), "{:?}", before.0);

    for keys in ["end enter", "end shift-enter"] {
        press(keys, cx);
        assert_eq!((text(&editor, cx), marks(&panel, cx)), before, "{keys}");
    }
    let conflict = conflict(&editor, cx);
    assert!(toasts(&workbench, cx).contains(&(Level::Info, conflict)));
}

#[gpui::test]
fn shift_enter_restores_as_one_edit(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let panel = shown_panel(&workbench, branches, cx);
    let editor = editor(&workbench, cx);

    press("down down shift-enter", cx);

    assert_eq!(text(&editor, cx), "axone\n");
    // A new change, made from 3 and current.
    let restored = [
        (4, false, true),
        (3, false, false),
        (2, false, false),
        (1, false, false),
        (0, false, false),
    ];
    assert_eq!(marks(&panel, cx), restored);
    assert_eq!(selected(&panel, cx), Some(0));
    assert_eq!(shown(&workbench, cx), (true, true));

    focus_editor(&workbench, cx);
    press("cmd-z", cx);
    assert_eq!(text(&editor, cx), "abone\n");
}

#[gpui::test]
fn q_and_escape_hide_the_panel(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;

    // Escape, from the list and from nothing else.
    run("undo_tree.show", cx);
    press("escape", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));

    // Without vim, q isn't the panel's.
    run("undo_tree.show", cx);
    press("q", cx);
    assert_eq!(shown(&workbench, cx), (true, true));

    cx.update(|_, cx| set_vim_enabled(cx, true));
    draw(cx);
    press("q", cx);
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));
}

/// The panel shown over `a.txt`, focused while the editor's vim insert
/// session, opened with `o`, has an autoindent nothing was typed after.
/// Rows: the opened line, `x` (2), the indent (1), Original.
fn shown_mid_insert(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    cx.update(|_, cx| set_vim_enabled(cx, true));
    let history = |buffer: &mut Buffer| {
        edit(buffer, 0, "    ");
        edit(buffer, 4, "x");
    };
    shown_panel(workbench, history, cx);
    focus_editor(workbench, cx);
    press("o", cx);
    let editor = editor(workbench, cx);
    assert_eq!(text(&editor, cx), "    xone\n    \n");
    run("undo_tree.show", cx);
    editor
}

#[gpui::test]
fn enter_during_a_vim_insert(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let editor = shown_mid_insert(&workbench, cx);
    let panel = panel(&workbench, cx);

    // The current state: nothing happens, the autoindent kept.
    let before = marks(&panel, cx);
    press("down enter", cx);
    assert_eq!(text(&editor, cx), "    xone\n    \n");
    assert_eq!(marks(&panel, cx), before);

    press("down down enter", cx);
    assert_eq!(text(&editor, cx), "    one\n");
}

#[gpui::test]
fn shift_enter_during_a_vim_insert(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let editor = shown_mid_insert(&workbench, cx);

    press("down down down shift-enter", cx);

    assert_eq!(text(&editor, cx), "    one\n");
}

/// Restores change 2 and does `meanwhile` before its diff is done.
fn restore_then(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    meanwhile: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>),
) {
    let editor = editor(workbench, cx);
    let buffer = editor.read_with(cx, |editor, _| editor.model().buffer().id());
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.restore_undo_state(buffer, 2, window, cx);
            meanwhile(workbench, window, cx);
        });
    });
    cx.run_until_parked();
    draw(cx);
}

#[gpui::test]
fn hiding_during_a_restore_keeps_focus_on_the_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    shown_panel(&workbench, branches, cx);

    restore_then(&workbench, cx, |workbench, window, cx| {
        workbench.hide_undo_tree(window, cx);
    });

    assert_eq!(text(&editor(&workbench, cx), cx), "axone\n");
    assert_eq!(shown(&workbench, cx), (false, false));
    assert!(editor_focused(&workbench, cx));
}

#[gpui::test]
fn another_tab_during_a_restore_keeps_focus_and_selection(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    let panel = shown_panel(&workbench, branches, cx);
    let restored = editor(&workbench, cx);

    let other = dir.path().join("b.txt");
    restore_then(&workbench, cx, |workbench, window, cx| {
        let pane = workbench.pane().clone();
        pane.update(cx, |pane, cx| pane.open(other, window, cx));
    });

    assert_eq!(text(&restored, cx), "axone\n");
    assert_eq!(shown(&workbench, cx), (true, false));
    assert!(editor_focused(&workbench, cx));
    assert_eq!(selected(&panel, cx), None);
}

#[gpui::test]
fn a_stale_restore_leaves_a_new_vim_insert_alone(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, mut vcx) = window(cx, dir.path());
    let cx = &mut vcx;
    cx.update(|_, cx| set_vim_enabled(cx, true));
    let history = |buffer: &mut Buffer| edit(buffer, 0, "    ");
    shown_panel(&workbench, history, cx);
    focus_editor(&workbench, cx);
    let editor = editor(&workbench, cx);
    let buffer = editor.read_with(cx, |editor, _| editor.model().buffer().id());

    // `o` before the diff to the original text is done.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.restore_undo_state(buffer, 0, window, cx);
        });
    });
    cx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("o").unwrap(), cx);
    });
    cx.run_until_parked();
    draw(cx);

    assert_eq!(text(&editor, cx), "    one\n    \n");
    assert_eq!(toasts(&workbench, cx).len(), 1);
}
