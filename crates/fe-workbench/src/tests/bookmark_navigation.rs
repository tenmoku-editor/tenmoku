//! Going to bookmarks (T2522) in a headless workbench: Next and Previous
//! Bookmark across files from the caret, wrapping and passing over a file
//! gone from the disk, and Go to Bookmark…'s picker listing, narrowing,
//! previewing and opening.

use std::{fs, path::PathBuf};

use fe_gpui::EditorView;
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};

use super::{draw, open_file, open_root, run_command, slashed};
use crate::{
    Picker, PickerDelegate as _, Workbench,
    bookmarks::{set_state_dir, state_file},
    bookmarks_picker::BookmarksPicker,
};

/// A workbench on a folder of `a.txt` (`a_text(n)` on line `n`, 200 lines)
/// and `b/c.txt` (`c1` to `c5`), whose saved bookmarks are `saved`,
/// showing `a.txt`, its editor focused.
struct Opened<'a> {
    _dir: tempfile::TempDir,
    _state: tempfile::TempDir,
    root: PathBuf,
    workbench: Entity<Workbench>,
    editor: Entity<EditorView>,
    cx: &'a mut VisualTestContext,
}

fn a_text(n: u32) -> String {
    match n {
        3 => "let config = load();".to_owned(),
        n => format!("line {n}"),
    }
}

fn opened(cx: &mut TestAppContext, saved: Vec<Value>) -> Opened<'_> {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let a: String = (1..=200).map(|n| a_text(n) + "\n").collect();
    fs::write(root.join("a.txt"), a).unwrap();
    fs::create_dir_all(root.join("b")).unwrap();
    fs::write(root.join("b/c.txt"), "c1\nc2\nc3\nc4\nc5\n").unwrap();
    let state = tempfile::tempdir().unwrap();
    let file = state_file(state.path(), &root);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, json!({ "bookmarks": saved }).to_string()).unwrap();
    let state_dir = state.path().to_owned();
    cx.update(|cx| set_state_dir(cx, Some(state_dir)));
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, _| window.activate_window());
    let editor = open_file(&workbench, &root.join("a.txt"), cx);
    Opened {
        _dir: dir,
        _state: state,
        root,
        workbench,
        editor,
        cx,
    }
}

/// Puts the caret at the start of `row` of `editor`.
fn caret_to(editor: &Entity<EditorView>, row: u32, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| {
        let offset = editor.model().text().row_start(row);
        editor.model_mut().set_cursor(offset);
        cx.notify();
    });
    draw(cx);
}

/// The active editor's file, from `root` with `/`s, and its primary
/// caret's line (from 1).
fn at(o: &mut Opened<'_>) -> (String, u32) {
    let root = o.root.clone();
    o.workbench.read_with(o.cx, |workbench, cx| {
        let editor = workbench.active_editor(cx).expect("a file is shown");
        let model = editor.read(cx).model();
        let path = model.path().expect("a file").strip_prefix(&root).unwrap();
        let row = (model.text())
            .offset_to_point(model.primary_selection().head())
            .row;
        (slashed(path.to_string_lossy()), row + 1)
    })
}

/// Runs `id`, then lets the file it opens land.
fn go(o: &mut Opened<'_>, id: &str) -> (String, u32) {
    run_command(id, o.cx);
    draw(o.cx);
    at(o)
}

fn place(path: &str, line: u32) -> (String, u32) {
    (path.to_owned(), line)
}

#[gpui::test]
fn next_and_previous_cross_files_and_wrap(cx: &mut TestAppContext) {
    // `aa.txt`, between `a.txt` and `b/c.txt` in path order, is gone.
    let mut o = opened(
        cx,
        vec![
            json!({"path": "b/c.txt", "line": 2, "text": "c2"}),
            json!({"path": "a.txt", "line": 8, "text": "line 8"}),
            json!({"path": "aa.txt", "line": 1, "text": "gone"}),
            json!({"path": "a.txt", "line": 3, "text": "let config = load();"}),
        ],
    );
    caret_to(&o.editor.clone(), 0, o.cx);

    // From line 1: on through a.txt, past the gone file, opening b/c.txt,
    // then round to the first.
    assert_eq!(go(&mut o, "bookmarks.next"), place("a.txt", 3));
    assert_eq!(go(&mut o, "bookmarks.next"), place("a.txt", 8));
    assert_eq!(go(&mut o, "bookmarks.next"), place("b/c.txt", 2));
    assert_eq!(go(&mut o, "bookmarks.next"), place("a.txt", 3));

    // Back: round to the last, then past the gone file to a.txt.
    assert_eq!(go(&mut o, "bookmarks.previous"), place("b/c.txt", 2));
    assert_eq!(go(&mut o, "bookmarks.previous"), place("a.txt", 8));
    assert_eq!(go(&mut o, "bookmarks.previous"), place("a.txt", 3));

    // From a line between two, either way.
    let editor = o.editor.clone();
    caret_to(&editor, 4, o.cx);
    assert_eq!(go(&mut o, "bookmarks.next"), place("a.txt", 8));
    caret_to(&editor, 4, o.cx);
    assert_eq!(go(&mut o, "bookmarks.previous"), place("a.txt", 3));

    // An edit above moves them in the buffer: the caret goes where they
    // are now, not where they were saved.
    caret_to(&editor, 0, o.cx);
    o.cx.simulate_input("new\n");
    draw(o.cx);
    caret_to(&editor, 0, o.cx);
    assert_eq!(go(&mut o, "bookmarks.next"), place("a.txt", 4));
}

/// Runs `bookmarks.list`: its picker.
fn list(o: &mut Opened<'_>) -> Entity<Picker<BookmarksPicker>> {
    run_command("bookmarks.list", o.cx);
    (o.workbench
        .read_with(o.cx, |workbench, cx| workbench.bookmarks_picker(cx)))
    .expect("the picker shows")
}

/// The picker's rows: each label, `path:line` with `/`s, and whether its
/// file is gone.
fn rows(picker: &Entity<Picker<BookmarksPicker>>, cx: &mut VisualTestContext) -> Vec<Row> {
    let labels = picker.read_with(cx, |picker, _| picker.delegate.labels());
    (labels.into_iter())
        .map(|(label, at, gone)| (label, slashed(at), gone))
        .collect()
}

type Row = (String, String, bool);

fn row(label: &str, at: &str) -> Row {
    (label.to_owned(), at.to_owned(), false)
}

/// Types `query` into the picker's input.
fn query(picker: &Entity<Picker<BookmarksPicker>>, query: &str, cx: &mut VisualTestContext) {
    let input = picker.read_with(cx, |picker, _| picker.input().clone());
    input.update(cx, |input, cx| input.set_text(query, cx));
    picker.update(cx, |picker, cx| {
        picker.delegate.update_matches(query.to_owned(), cx)
    });
    draw(cx);
}

#[gpui::test]
fn go_to_bookmark_lists_matches_and_opens(cx: &mut TestAppContext) {
    let mut o = opened(
        cx,
        vec![
            json!({"path": "b/c.txt", "line": 2, "text": "c2"}),
            json!({"path": "a.txt", "line": 150, "text": "line 150"}),
            json!({"path": "a.txt", "line": 3, "name": "setup", "text": "let config = load();"}),
            json!({"path": "gone.txt", "line": 1, "text": "gone"}),
        ],
    );
    let editor = o.editor.clone();
    let state = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| {
            (
                editor.scroll_top(),
                editor.model().primary_selection().range,
            )
        })
    };
    let shows = |row: u32, cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| editor.shows_buffer_row(row).expect("drawn"))
    };
    let before = state(o.cx);

    // In path then line order: the name, else the line's text, then where;
    // a gone file's row says so. Opening previews nothing.
    let picker = list(&mut o);
    let all = vec![
        row("setup", "a.txt:3"),
        row("line 150", "a.txt:150"),
        row("c2", "b/c.txt:2"),
        ("gone".to_owned(), "gone.txt:1".to_owned(), true),
    ];
    assert_eq!(rows(&picker, o.cx), all);
    assert_eq!(state(o.cx), before);

    // Typing narrows by the name, the path and a named one's line's text.
    query(&picker, "setup", o.cx);
    assert_eq!(rows(&picker, o.cx), [row("setup", "a.txt:3")]);
    query(&picker, "config", o.cx);
    assert_eq!(rows(&picker, o.cx), [row("setup", "a.txt:3")]);
    query(&picker, "c.txt", o.cx);
    assert_eq!(rows(&picker, o.cx), [row("c2", "b/c.txt:2")]);
    query(&picker, "", o.cx);
    assert_eq!(rows(&picker, o.cx), all);

    // Selecting the row on line 150 previews it in a.txt; the caret stays.
    picker.update(o.cx, |picker, cx| picker.select(1, cx));
    draw(o.cx);
    assert!(shows(149, o.cx), "the bookmark's line is previewed");
    assert!(!shows(0, o.cx));
    let (top, caret) = state(o.cx);
    assert!(top > 0., "scrolled");
    assert_eq!(caret, before.1, "a preview leaves the caret");

    // Escape puts the scroll back.
    o.cx.simulate_keystrokes("escape");
    draw(o.cx);
    assert_eq!(state(o.cx), before);

    // Enter on a gone file's row says so, and the picker stays.
    let picker = list(&mut o);
    query(&picker, "gone", o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert!(
        o.workbench
            .read_with(o.cx, |workbench, cx| workbench.bookmarks_picker(cx))
            .is_some()
    );
    assert_eq!(at(&mut o), place("a.txt", 1));

    // Enter opens the row's file at its line.
    query(&picker, "c.txt", o.cx);
    o.cx.simulate_keystrokes("enter");
    draw(o.cx);
    assert!(
        o.workbench
            .read_with(o.cx, |workbench, cx| workbench.bookmarks_picker(cx))
            .is_none()
    );
    assert_eq!(at(&mut o), place("b/c.txt", 2));
}
