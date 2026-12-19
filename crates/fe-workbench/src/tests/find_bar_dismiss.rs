//! Escape in the editor closes an open find bar when nothing nearer wants
//! it, and the bar has a close button.

use gpui::TestAppContext;
use gpui::{Entity, VisualTestContext};

use fe_gpui::{EditorView, commands::RunCommand, set_vim_enabled};

use super::{
    completion_as_you_type::{DELAY, open_at_end, shown, wait},
    find_bar::{draw, editor, editor_focused, focus, open, opened, pane, run},
    lsp::Lsp,
};
use crate::Pane;

/// A pane with the bar open on `a.txt` and the editor focused again, as
/// after a vim `/`.
fn bar_open(
    cx: &mut TestAppContext,
    vim: bool,
) -> (
    tempfile::TempDir,
    Entity<Pane>,
    Entity<EditorView>,
    &mut VisualTestContext,
) {
    cx.update(|cx| set_vim_enabled(cx, vim));
    let (dir, workbench, cx) = opened(cx, &[("a.txt", "foo one\nfoo two\n")]);
    let pane = pane(&workbench, cx);
    let editor = editor(&pane, cx);
    run("find.show", cx);
    assert!(open(&pane, cx));
    focus(&editor, cx);
    assert!(editor_focused(&editor, cx));
    (dir, pane, editor, cx)
}

#[gpui::test]
fn escape_in_the_editor_closes_the_find_bar(cx: &mut TestAppContext) {
    let (_dir, pane, editor, cx) = bar_open(cx, false);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!open(&pane, cx));
    assert!(editor_focused(&editor, cx));
}

#[gpui::test]
fn escape_in_vim_normal_mode_closes_the_find_bar(cx: &mut TestAppContext) {
    let (_dir, pane, editor, cx) = bar_open(cx, true);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!open(&pane, cx));
    assert!(editor_focused(&editor, cx));
}

#[gpui::test]
fn escape_in_vim_insert_mode_only_leaves_insert_mode(cx: &mut TestAppContext) {
    let (_dir, pane, _editor, cx) = bar_open(cx, true);
    cx.simulate_keystrokes("i");
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(open(&pane, cx), "the first escape leaves insert mode");
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!open(&pane, cx), "the second closes the bar");
}

#[gpui::test]
fn escape_with_several_carets_goes_back_to_one_first(cx: &mut TestAppContext) {
    let (_dir, pane, editor, cx) = bar_open(cx, false);
    cx.simulate_keystrokes("cmd-d cmd-d");
    draw(cx);
    assert!(editor.read_with(cx, |editor, _| editor.model().selections().len() > 1));
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(open(&pane, cx));
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!open(&pane, cx));
}

#[gpui::test]
fn escape_with_a_completion_menu_closes_the_menu_first(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    open_at_end(&mut s, "notes.txt", "alphabet alpine zebra\n", false);
    let editor = open_at_end(&mut s, "todo.txt", "algebra\n", false);
    let pane = (s.workbench).read_with(&s.cx, |workbench, _| workbench.pane().clone());
    run("find.show", &mut s.cx);
    focus(&editor, &mut s.cx);
    s.cx.simulate_keystrokes("a l p");
    wait(&mut s, DELAY);
    s.until("the menu", |s| shown(s, &editor));
    s.cx.simulate_keystrokes("escape");
    s.draw();
    assert!(!shown(&s, &editor));
    assert!(open(&pane, &mut s.cx), "the menu took the escape");
    s.cx.simulate_keystrokes("escape");
    s.draw();
    assert!(!open(&pane, &mut s.cx));
}

#[gpui::test]
fn the_close_button_closes_the_bar(cx: &mut TestAppContext) {
    let (_dir, pane, editor, cx) = bar_open(cx, false);
    let at = cx
        .debug_bounds("find-close")
        .expect("a close button")
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    draw(cx);
    assert!(!open(&pane, cx));
    assert!(editor_focused(&editor, cx));
}

#[gpui::test]
fn find_close_runs_from_the_editor(cx: &mut TestAppContext) {
    let (_dir, pane, _editor, cx) = bar_open(cx, false);
    // As a palette pick: the editor's frame carries the bar's flag.
    cx.update(|window, cx| {
        let context: fe_command::ContextStack = [
            fe_command::ContextFrame::new("workbench"),
            fe_command::ContextFrame::new("editor").flag("find_open"),
        ]
        .into_iter()
        .collect();
        let invocation = fe_command::Invocation::of("find.close")
            .unwrap()
            .context(context);
        window.dispatch_action(Box::new(RunCommand(invocation)), cx);
    });
    draw(cx);
    assert!(!open(&pane, cx));
}
