//! Emmet: Wrap with Abbreviation (`emmet.wrap_with_abbreviation`): the
//! selection or the caret's line wrapped in an abbreviation typed in a
//! prompt that previews it; a repeated element taking a line each; JSX's
//! `className`; CSS refused; Escape and an unparsable abbreviation leaving
//! the text alone; one undo.

use fe_gpui::EditorView;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use super::{
    draw,
    embedded_shading::{open, workbench, write},
    run_command_in, toasts,
};
use crate::{
    Workbench,
    emmet_wrap::{EMMET_WRAP, EmmetWrapPicker},
    picker::PickerDelegate as _,
};

/// `text` opened as a file `name`, the bytes `select` of it selected, and
/// the command run.
fn prompted<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    text: &str,
    select: std::ops::Range<usize>,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    Entity<EditorView>,
    &'a mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    let editor = open(&workbench, &write(&dir, name, text), cx);
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    editor.update(cx, |view, _| view.model_mut().select_range(select, false));
    draw(cx);
    run_command_in("emmet.wrap_with_abbreviation", &["workbench", "editor"], cx);
    (dir, workbench, editor, cx)
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |view, _| view.model().text().to_string())
}

/// The prompt's (match count, status), if it shows.
fn prompt(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<(usize, String)> {
    let picker = workbench.read_with(cx, |workbench, cx| {
        workbench.snippet_picker::<EmmetWrapPicker>(EMMET_WRAP, cx)
    })?;
    Some(picker.read_with(cx, |picker, _| {
        (picker.delegate.match_count(), picker.delegate.status_text())
    }))
}

/// Types `abbreviation` and presses Enter.
fn wrap(abbreviation: &str, cx: &mut VisualTestContext) {
    cx.simulate_input(abbreviation);
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
}

const BODY: &str = "<body>\nHello\n</body>\n";

#[gpui::test]
fn the_selection_goes_in_the_element(cx: &mut TestAppContext) {
    let (_dir, workbench, editor, cx) = prompted(cx, "a.html", BODY, 7..12);
    wrap("div.box", cx);
    assert_eq!(
        text(&editor, cx),
        "<body>\n<div class=\"box\">Hello</div>\n</body>\n"
    );
    assert_eq!(prompt(&workbench, cx), None);
}

#[gpui::test]
fn three_lines_make_three_items(cx: &mut TestAppContext) {
    let source = "<body>\n  one\n  two\n  three\n</body>\n";
    // Whole rows, with the last one's break.
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", source, 7..27);
    wrap("ul>li*", cx);
    let wrapped = text(&editor, cx);
    let rows: Vec<&str> = wrapped.lines().map(str::trim).collect();
    assert_eq!(
        rows,
        [
            "<body>",
            "<ul>",
            "<li>one</li>",
            "<li>two</li>",
            "<li>three</li>",
            "</ul>",
            "</body>"
        ],
        "{wrapped}"
    );
    // The first row's indentation stays; the rest follow it.
    assert!(wrapped.contains("\n  <ul>\n"), "{wrapped}");
    assert!(wrapped.contains("\n      <li>two</li>\n"), "{wrapped}");
}

#[gpui::test]
fn no_selection_wraps_the_carets_line(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, cx) =
        prompted(cx, "a.html", "<body>\n  Hello  \n</body>\n", 10..10);
    wrap("p", cx);
    assert_eq!(text(&editor, cx), "<body>\n  <p>Hello</p>  \n</body>\n");
}

#[gpui::test]
fn the_status_previews_and_a_bad_abbreviation_keeps_the_prompt(cx: &mut TestAppContext) {
    let (_dir, workbench, editor, cx) = prompted(cx, "a.html", BODY, 7..12);
    assert_eq!(prompt(&workbench, cx), Some((0, String::new())));
    cx.simulate_input("p");
    draw(cx);
    assert_eq!(prompt(&workbench, cx), Some((1, "<p>…</p>".to_owned())));
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("ul>");
    draw(cx);
    let (count, status) = prompt(&workbench, cx).unwrap();
    assert_eq!(count, 0);
    assert!(status.contains("invalid abbreviation"), "{status}");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(prompt(&workbench, cx).is_some());
    assert_eq!(text(&editor, cx), BODY);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert_eq!(prompt(&workbench, cx), None);
    assert_eq!(text(&editor, cx), BODY);
}

#[gpui::test]
fn jsx_children_take_class_name(cx: &mut TestAppContext) {
    let source = "export const a = (\n  <div>\n    Hello\n  </div>\n);\n";
    let at = source.find("Hello").unwrap();
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.tsx", source, at..at + 5);
    wrap("p.x", cx);
    let wrapped = text(&editor, cx);
    assert!(
        wrapped.contains("<p className=\"x\">Hello</p>"),
        "{wrapped}"
    );
}

#[gpui::test]
fn css_is_refused_with_a_message(cx: &mut TestAppContext) {
    let source = "a {\n  color: red;\n}\n";
    let at = source.find("color").unwrap();
    let (_dir, workbench, editor, cx) = prompted(cx, "a.css", source, at..at + 5);
    assert_eq!(prompt(&workbench, cx), None);
    assert_eq!(
        toasts(&workbench, cx),
        ["Can't wrap in an abbreviation here: Emmet wraps markup"]
    );
    assert_eq!(text(&editor, cx), source);
}

#[gpui::test]
fn one_undo_restores_the_text(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", BODY, 7..12);
    wrap("div>p", cx);
    assert_ne!(text(&editor, cx), BODY);
    run_command_in("editor.undo", &["workbench", "editor"], cx);
    assert_eq!(text(&editor, cx), BODY);
}

#[gpui::test]
fn a_changed_buffer_is_left_alone(cx: &mut TestAppContext) {
    let (_dir, workbench, editor, cx) = prompted(cx, "a.html", BODY, 7..12);
    cx.simulate_input("p");
    draw(cx);
    // Something else edits the text while the prompt is open.
    editor.update(cx, |view, _| {
        view.model_mut().select_range(0..0, false);
        view.model_mut().insert("<!-- new -->\n");
    });
    let changed = text(&editor, cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(text(&editor, cx), changed);
    assert_eq!(prompt(&workbench, cx), None);
    assert_eq!(
        toasts(&workbench, cx),
        ["The text changed while the prompt was open, so nothing was wrapped"]
    );
}

#[gpui::test]
fn indentation_is_spaces_and_tabs_only(cx: &mut TestAppContext) {
    // One space, then an em space: the em space isn't indentation, so
    // nothing is common and nothing is cut inside a character.
    let source = "<body>\n one\n\u{2003}two\n</body>\n";
    let end = source.find("\n</body>").unwrap();
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", source, 7..end + 1);
    wrap("ul>li*", cx);
    let wrapped = text(&editor, cx);
    assert!(wrapped.contains("<li> one</li>"), "{wrapped}");
    assert!(wrapped.contains("<li>\u{2003}two</li>"), "{wrapped}");
}

#[gpui::test]
fn a_deeper_first_row_keeps_its_relative_indentation(cx: &mut TestAppContext) {
    let source = "<body>\n    one\n  two\n</body>\n";
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", source, 7..20);
    wrap("ul>li*", cx);
    let wrapped = text(&editor, cx);
    let rows: Vec<&str> = wrapped.lines().map(str::trim).collect();
    assert_eq!(
        rows,
        [
            "<body>",
            "<ul>",
            "<li>  one</li>",
            "<li>two</li>",
            "</ul>",
            "</body>"
        ],
        "{wrapped}"
    );
}

#[gpui::test]
fn selected_trailing_space_stays_inside(cx: &mut TestAppContext) {
    let source = "<p>Hello world</p>\n";
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", source, 3..9);
    wrap("span", cx);
    assert_eq!(text(&editor, cx), "<p><span>Hello </span>world</p>\n");
}

#[gpui::test]
fn whole_elements_wrap(cx: &mut TestAppContext) {
    // The whole file, tags at both ends.
    let (_dir, _workbench, editor, cx) = prompted(cx, "a.html", "<p>Hello</p>", 0..12);
    wrap("div", cx);
    assert_eq!(text(&editor, cx), "<div>\n    <p>Hello</p>\n</div>");
    // One of two adjacent elements, in a third.
    let source = "<div><p>a</p><p>b</p></div>\n";
    let (_dir, _workbench, editor, cx) = prompted(cx, "b.html", source, 5..13);
    wrap("section", cx);
    assert_eq!(
        text(&editor, cx),
        "<div><section>\n    <p>a</p>\n</section><p>b</p></div>\n"
    );
}

#[gpui::test]
fn what_the_text_makes_too_much_of_is_said_in_the_status(cx: &mut TestAppContext) {
    let source = format!("<body>\n{}</body>\n", "a\n".repeat(1100));
    let (_dir, workbench, editor, cx) = prompted(cx, "a.html", &source, 7..7 + 2200);
    cx.simulate_input("ul>li*");
    draw(cx);
    let (count, status) = prompt(&workbench, cx).unwrap();
    assert_eq!(count, 0);
    assert!(status.contains("too much"), "{status}");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(prompt(&workbench, cx).is_some());
    assert_eq!(text(&editor, cx), source);
}
