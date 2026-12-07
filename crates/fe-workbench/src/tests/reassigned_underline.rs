//! Reassigned names underlined in a real workbench, on a paused clock.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_editor::decorations::{DecorationKind, Tint};
use fe_gpui::EditorView;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use tempfile::TempDir;

use crate::{Launch, Workbench, reassigned_underline::REST};

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Long enough for the language to load, the parse to land and the marks
/// to be found.
pub(super) fn settle(cx: &mut VisualTestContext) {
    draw(cx);
    for _ in 0..6 {
        cx.executor().advance_clock(REST);
        cx.run_until_parked();
        draw(cx);
    }
}

pub(super) fn workbench(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = crate::tests::open(cx, launch);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    (workbench, cx)
}

pub(super) fn write(dir: &TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

pub(super) fn open(
    workbench: &Entity<Workbench>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> Entity<EditorView> {
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let path = path.to_owned();
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    settle(cx);
    workbench
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .expect("the file is shown")
}

/// Each `SyntaxUnderline` in `editor`: the text under it, the name of the
/// colour it's drawn in and its tint.
fn underlined(
    editor: &Entity<EditorView>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String, Tint)> {
    editor.read_with(cx, |view, _| {
        let model = view.model();
        let text = model.text().to_string();
        (model.decorations(0..text.len()).into_iter())
            .filter_map(|item| match item.kind {
                DecorationKind::SyntaxUnderline(name) => {
                    Some((text[item.range].to_owned(), name.to_string(), item.tint))
                }
                _ => None,
            })
            .collect()
    })
}

/// The text under each underline, in order.
pub(super) fn names(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<String> {
    (underlined(editor, cx).into_iter())
        .map(|(text, _, _)| text)
        .collect()
}

/// Replaces the first `from` in `editor`'s text with `to`.
fn replace(editor: &Entity<EditorView>, from: &str, to: &str, cx: &mut VisualTestContext) {
    editor.update(cx, |view, cx| {
        let at = view.model().text().to_string().find(from).unwrap();
        view.model_mut().select_range(at..at + from.len(), false);
        view.model_mut().insert(to);
        cx.notify();
    });
}

const TYPESCRIPT: &str = "\
let count = 0;
count += 1;
const k = 2;
function f(p: number) {
  p = k;
  return p + count;
}
";

#[gpui::test]
fn a_typescript_buffer_underlines_its_reassigned_names_and_follows_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.ts", TYPESCRIPT);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    let variable = |name: &str| (name.to_owned(), "variable".to_owned(), Tint::Muted);
    let parameter = |name: &str| {
        (
            name.to_owned(),
            "variable.parameter".to_owned(),
            Tint::Muted,
        )
    };
    assert_eq!(
        underlined(&editor, cx),
        [
            variable("count"),
            variable("count"),
            parameter("p"),
            parameter("p"),
            parameter("p"),
            variable("count"),
        ]
    );

    // The `+=` taken out: `count` is bound once, and its marks go.
    replace(&editor, "count += 1;\n", "", cx);
    settle(cx);
    assert_eq!(names(&editor, cx), ["p", "p", "p"]);

    // `k` made a `let` and assigned again: it is marked too.
    replace(&editor, "const k = 2;", "let k = 2;\nk = 3;", cx);
    settle(cx);
    assert_eq!(names(&editor, cx), ["k", "k", "p", "p", "k", "p"]);
}

#[gpui::test]
fn a_python_buffer_underlines_its_reassigned_names_and_follows_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(
        &dir,
        "a.py",
        "def f(items):\n    total = 0\n    for item in items:\n        total += item\n    return total\n",
    );
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert_eq!(
        underlined(&editor, cx),
        ["total", "total", "total"].map(|name| (
            name.to_owned(),
            "variable".to_owned(),
            Tint::Muted
        ))
    );

    // Assigning the parameter marks it too.
    replace(
        &editor,
        "    total = 0\n",
        "    items = list(items)\n    total = 0\n",
        cx,
    );
    settle(cx);
    assert_eq!(
        names(&editor, cx),
        [
            "items", "items", "items", "total", "items", "total", "total"
        ]
    );

    // The augmented assignment gone: `total` is bound once.
    replace(&editor, "total += item", "print(item)", cx);
    settle(cx);
    assert_eq!(names(&editor, cx), ["items", "items", "items", "items"]);
}

#[gpui::test]
fn a_rust_buffer_gets_no_reassigned_underlines(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // rust-analyzer's `mutable` marks are Rust's (lsp_semantic_tokens), and
    // this path adds none of its own.
    let path = write(
        &dir,
        "main.rs",
        "fn main() {\n    let mut a = 1;\n    a = 2;\n}\n",
    );
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    let language = editor.read_with(cx, |view, _| view.syntax().map(|it| it.language().name()));
    assert_eq!(language, Some("rust"), "the grammar has loaded");
    assert_eq!(underlined(&editor, cx), []);
}
