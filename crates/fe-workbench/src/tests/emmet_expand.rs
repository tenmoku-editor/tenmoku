//! Emmet: Expand Abbreviation (`emmet.expand_abbreviation`): the
//! abbreviation typed before the caret becomes its expansion, the first
//! tabstop selected and Tab going on to the next; HTML, CSS and JSX as
//! where the caret is says; an unknown word left as it is; one undo
//! restoring the abbreviation.

use fe_gpui::EditorView;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{
    draw,
    embedded_shading::{open, workbench, write},
    run_command_in, toasts,
};
use crate::Workbench;

/// `before` and `after` opened as a file `name`, the caret between them, and
/// `typed` typed there, as a user would before expanding.
fn typed<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    (before, after): (&str, &str),
    typed: &str,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    let editor = open(
        &workbench,
        &write(&dir, name, &format!("{before}{after}")),
        cx,
    );
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    editor.update(cx, |view, _| {
        view.model_mut()
            .select_range(before.len()..before.len(), false)
    });
    cx.simulate_input(typed);
    draw(cx);
    (dir, workbench, editor, cx)
}

fn expand(cx: &mut VisualTestContext) {
    run_command_in("emmet.expand_abbreviation", &["workbench", "editor"], cx);
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |view, _| view.model().text().to_string())
}

/// The text of each selection.
fn selected(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        (model.selections().into_iter())
            .map(|selection| model.text().slice_to_string(selection.range))
            .collect()
    })
}

/// The caret's offset, with one empty selection.
fn caret(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    editor.read_with(cx, |view, _| {
        let selections = view.model().selections();
        assert_eq!(selections.len(), 1);
        assert!(selections[0].range.is_empty(), "{selections:?}");
        selections[0].head()
    })
}

#[gpui::test]
fn html_list_its_stops_and_one_undo(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, cx) =
        typed(cx, "a.html", ("<body>\n", "\n</body>\n"), "ul>li.item*3");
    assert_eq!(text(&editor, cx), "<body>\nul>li.item*3\n</body>\n");
    expand(cx);
    let expanded = text(&editor, cx);
    let item = "<li class=\"item\"></li>";
    let rows: Vec<&str> = expanded.lines().map(str::trim).collect();
    assert_eq!(
        rows,
        ["<body>", "<ul>", item, item, item, "</ul>", "</body>"],
        "{expanded}"
    );
    // The caret in the first <li>, then Tab to the second.
    let first = expanded.find("\"item\">").unwrap() + "\"item\">".len();
    assert_eq!(caret(&editor, cx), first);
    run_command_in("editor.tab", &["workbench", "editor"], cx);
    let second = first + expanded[first..].find("\"item\">").unwrap() + "\"item\">".len();
    assert_eq!(caret(&editor, cx), second);
    assert_eq!(text(&editor, cx), expanded, "Tab only moves");

    // One undo: the abbreviation back.
    run_command_in("editor.undo", &["workbench", "editor"], cx);
    assert_eq!(text(&editor, cx), "<body>\nul>li.item*3\n</body>\n");
}

#[gpui::test]
fn css_in_a_rule(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, cx) = typed(cx, "a.css", ("a {\n  ", "\n}\n"), "m10");
    expand(cx);
    assert_eq!(text(&editor, cx), "a {\n  margin: 10px;\n}\n");
    assert_eq!(caret(&editor, cx), "a {\n  margin: 10px;".len());
}

#[gpui::test]
fn jsx_in_tsx_children(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, cx) = typed(
        cx,
        "a.tsx",
        ("const a = <div>", "</div>;\n"),
        "label[for=a]",
    );
    expand(cx);
    assert_eq!(
        text(&editor, cx),
        "const a = <div><label htmlFor=\"a\"></label></div>;\n"
    );
    assert_eq!(selected(&editor, cx), [""]);
}

#[gpui::test]
fn an_unknown_word_changes_nothing(cx: &mut TestAppContext) {
    let (_dir, workbench, editor, cx) = typed(cx, "a.html", ("<p>\n", "\n</p>\n"), "hello");
    let before = text(&editor, cx);
    expand(cx);
    assert_eq!(text(&editor, cx), before);
    assert_eq!(caret(&editor, cx), "<p>\nhello".len());
    assert_eq!(toasts(&workbench, cx), ["No abbreviation to expand"]);
}
