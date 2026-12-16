//! Line marks (`line_marks.rs`) on a payload of their own, a name: marks
//! following joins, a deleted row, a reload replacing rows, saves, a
//! restored backup and two buffers of one file, with no breakpoint store.

use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

use fe_buffer::{BufferId, DiskStamp, Origin, Text};
use fe_editor::EditorModel;
use fe_gpui::{EditorTheme, EditorView};
use gpui::{AppContext as _, Context, Entity, TestAppContext};

use crate::line_marks::{LineMarkHost, LineMarks};

const TEXT: &str = "zero\none\ntwo\nthree\nfour\nfive\n";

/// What the marks told their host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    Moved,
    Saved,
}

/// A host keeping names on lines.
struct Names {
    marks: LineMarks<&'static str>,
    told: Vec<Told>,
}

impl LineMarkHost for Names {
    type Payload = &'static str;

    fn line_marks(&mut self) -> &mut LineMarks<&'static str> {
        &mut self.marks
    }

    fn marks_moved(&mut self, _: PathBuf, _: &mut Context<Self>) {
        self.told.push(Told::Moved);
    }

    fn marks_saved(&mut self, _: PathBuf, _: &mut Context<Self>) {
        self.told.push(Told::Saved);
    }
}

/// A folder holding `a.txt` with [`TEXT`], and a host of names in it.
struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    names: Entity<Names>,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    cx.update(fe_gpui::init);
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let path = root.join("a.txt");
    fs::write(&path, TEXT).unwrap();
    let names = cx.new(|_| Names {
        marks: LineMarks::new(root),
        told: Vec::new(),
    });
    Fixture {
        _dir: dir,
        path,
        names,
    }
}

/// An editor of the file at `path`, read from disk: a buffer of its own.
fn editor(path: &Path, cx: &mut TestAppContext) -> Entity<EditorView> {
    let model = EditorModel::open(path).unwrap();
    cx.new(|cx| EditorView::new(model, EditorTheme::default_dark(cx), cx))
}

fn attach(f: &Fixture, editor: &Entity<EditorView>, cx: &mut TestAppContext) {
    f.names
        .update(cx, |names, cx| names.attach_editor(editor, cx));
}

fn buffer_of(editor: &Entity<EditorView>, cx: &mut TestAppContext) -> BufferId {
    editor.read_with(cx, |editor, _| editor.model().buffer().id())
}

fn text(editor: &Entity<EditorView>, cx: &mut TestAppContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().buffer().text().to_string())
}

/// The offset where `row` starts.
fn row_start(editor: &Entity<EditorView>, row: u32, cx: &mut TestAppContext) -> usize {
    editor.read_with(cx, |editor, _| {
        editor.model().buffer().text().row_start(row)
    })
}

/// Replaces `range` with `with`, as typing would, and lets the marks see it.
fn edit(editor: &Entity<EditorView>, range: Range<usize>, with: &str, cx: &mut TestAppContext) {
    editor.update(cx, |editor, cx| {
        (editor.model_mut().buffer_mut()).edit([(range, with)], Origin::User);
        cx.notify();
    });
    cx.run_until_parked();
}

/// Writes the editor's text to its file and marks it saved.
fn save(editor: &Entity<EditorView>, cx: &mut TestAppContext) {
    editor.update(cx, |editor, cx| {
        let path = editor.model().path().unwrap().to_owned();
        fs::write(&path, editor.model().buffer().text().to_string()).unwrap();
        editor.model_mut().buffer_mut().did_save();
        cx.notify();
    });
    cx.run_until_parked();
}

/// Writes `text` to the editor's file and reloads the buffer from it.
fn reload(editor: &Entity<EditorView>, text: &str, cx: &mut TestAppContext) {
    editor.update(cx, |editor, cx| {
        let path = editor.model().path().unwrap().to_owned();
        fs::write(&path, text).unwrap();
        let file = Text::from_reader_detecting(text.as_bytes()).unwrap();
        let stamp = DiskStamp::from_metadata(&fs::metadata(&path).unwrap()).unwrap();
        (editor.model_mut().buffer_mut()).reload(file, Some(stamp), Origin::User);
        cx.notify();
    });
    cx.run_until_parked();
}

fn toggle(f: &Fixture, buffer: BufferId, row: u32, name: &'static str, cx: &mut TestAppContext) {
    let added = f.names.update(cx, |names, _| {
        names.marks.toggle(&f.path, Some(buffer), row, || name)
    });
    assert!(added, "{name} added on row {row}");
}

/// The names shown in `buffer`, as (row from 0, name).
fn shown(f: &Fixture, buffer: BufferId, cx: &mut TestAppContext) -> Vec<(u32, &'static str)> {
    f.names.read_with(cx, |names, _| {
        (names.marks.shown(&f.path, Some(buffer)).into_iter())
            .map(|(row, mark)| (row, mark.payload))
            .collect()
    })
}

/// The names by their lines on disk, as (row from 0, name).
fn on_disk(f: &Fixture, cx: &mut TestAppContext) -> Vec<(u32, &'static str)> {
    f.names.read_with(cx, |names, _| {
        (names.marks.on_disk(&f.path).into_iter())
            .map(|(row, mark)| (row, mark.payload))
            .collect()
    })
}

/// What the marks told since last asked.
fn told(f: &Fixture, cx: &mut TestAppContext) -> Vec<Told> {
    f.names
        .update(cx, |names, _| std::mem::take(&mut names.told))
}

#[gpui::test]
fn a_join_moves_a_mark_onto_the_row_above_and_shows_two_as_one(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let a = editor(&f.path, cx);
    attach(&f, &a, cx);
    let buffer = buffer_of(&a, cx);
    toggle(&f, buffer, 0, "zero", cx);
    toggle(&f, buffer, 2, "two", cx);
    toggle(&f, buffer, 4, "four", cx);

    // `two` joined onto `one`: it goes up with its text, as do the rows
    // below.
    let newline = row_start(&a, 2, cx) - 1;
    edit(&a, newline..newline + 1, " ", cx);
    assert_eq!(text(&a, cx), "zero\none two\nthree\nfour\nfive\n");
    assert_eq!(
        shown(&f, buffer, cx),
        [(0, "zero"), (1, "two"), (3, "four")]
    );
    assert_eq!(told(&f, cx), [Told::Moved]);

    // Joined onto a row with its own: one shows, the first, the one above.
    let newline = row_start(&a, 1, cx) - 1;
    edit(&a, newline..newline + 1, " ", cx);
    assert_eq!(shown(&f, buffer, cx), [(0, "zero"), (2, "four")]);

    // Unsaved: the lines on disk stay as they were.
    assert_eq!(on_disk(&f, cx), [(0, "zero"), (2, "two"), (4, "four")]);
}

#[gpui::test]
fn a_deleted_row_moves_its_mark_to_the_row_in_its_place(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let a = editor(&f.path, cx);
    attach(&f, &a, cx);
    let buffer = buffer_of(&a, cx);
    toggle(&f, buffer, 2, "two", cx);
    toggle(&f, buffer, 4, "four", cx);

    let two = row_start(&a, 2, cx)..row_start(&a, 3, cx);
    edit(&a, two, "", cx);
    assert_eq!(text(&a, cx), "zero\none\nthree\nfour\nfive\n");
    assert_eq!(shown(&f, buffer, cx), [(2, "two"), (3, "four")]);

    // A row typed at the start of `four`'s pushes it down with its text.
    let four = row_start(&a, 3, cx);
    edit(&a, four..four, "new\n", cx);
    assert_eq!(shown(&f, buffer, cx), [(2, "two"), (4, "four")]);
}

#[gpui::test]
fn a_reload_replacing_rows_moves_marks_by_a_line_diff(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let a = editor(&f.path, cx);
    attach(&f, &a, cx);
    let buffer = buffer_of(&a, cx);
    toggle(&f, buffer, 1, "one", cx);
    toggle(&f, buffer, 2, "two", cx);
    toggle(&f, buffer, 4, "four", cx);
    told(&f, cx);

    // A row added above, `one` changed in place and rows changed below:
    // one edit from the first row to the last.
    reload(&a, "new\nzero\nONE\ntwo\nthree\nfour\nFIVE\nsix\n", cx);
    let rows = [(2, "one"), (3, "two"), (5, "four")];
    assert_eq!(shown(&f, buffer, cx), rows);
    assert_eq!(on_disk(&f, cx), rows, "a reload is the file on disk");
    assert_eq!(told(&f, cx), [Told::Moved, Told::Saved]);

    // Anchored in the reloaded text: the next edit moves them.
    let first = row_start(&a, 1, cx);
    edit(&a, 0..first, "", cx);
    assert_eq!(shown(&f, buffer, cx), [(1, "one"), (2, "two"), (4, "four")]);
}

#[gpui::test]
fn a_save_makes_the_rows_the_lines_on_disk(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let a = editor(&f.path, cx);
    attach(&f, &a, cx);
    let buffer = buffer_of(&a, cx);
    toggle(&f, buffer, 2, "two", cx);
    toggle(&f, buffer, 3, "three", cx);
    toggle(&f, buffer, 5, "five", cx);

    // A row above, and `three` joined onto `two`'s row.
    edit(&a, 0..0, "\n", cx);
    let newline = row_start(&a, 4, cx) - 1;
    edit(&a, newline..newline + 1, " ", cx);
    assert_eq!(shown(&f, buffer, cx), [(3, "two"), (5, "five")]);
    assert_eq!(on_disk(&f, cx), [(2, "two"), (3, "three"), (5, "five")]);
    told(&f, cx);

    // Saved: the rows are the lines on disk, the two on one row merged,
    // the first kept.
    save(&a, cx);
    assert_eq!(on_disk(&f, cx), [(3, "two"), (5, "five")]);
    assert_eq!(told(&f, cx), [Told::Saved]);

    // And a close leaves them there.
    f.names.update(cx, |names, cx| names.detach_editor(&a, cx));
    assert_eq!(on_disk(&f, cx), [(3, "two"), (5, "five")]);
}

#[gpui::test]
fn a_restored_backup_is_placed_by_reading_the_disk(cx: &mut TestAppContext) {
    let f = fixture(cx);
    f.names.update(cx, |names, _| {
        assert!(names.marks.add_on_disk(&f.path, 2, "two"));
        assert!(names.marks.add_on_disk(&f.path, 4, "four"));
        assert!(!names.marks.add_on_disk(&f.path, 4, "again"), "one a line");
    });

    // Text not on disk when the marks first see it, as a restored backup.
    let a = editor(&f.path, cx);
    edit(&a, 0..0, "new\nnewer\n", cx);
    attach(&f, &a, cx);
    let buffer = buffer_of(&a, cx);
    assert_eq!(shown(&f, buffer, cx), [(4, "two"), (6, "four")]);
    assert_eq!(told(&f, cx), [Told::Moved]);

    // Closed unsaved: on the lines on disk as they were.
    f.names.update(cx, |names, cx| names.detach_editor(&a, cx));
    assert_eq!(on_disk(&f, cx), [(2, "two"), (4, "four")]);
}

#[gpui::test]
fn two_buffers_of_one_file_each_keep_their_rows(cx: &mut TestAppContext) {
    let f = fixture(cx);
    let (a, b) = (editor(&f.path, cx), editor(&f.path, cx));
    attach(&f, &a, cx);
    attach(&f, &b, cx);
    let (one, two) = (buffer_of(&a, cx), buffer_of(&b, cx));
    assert_ne!(one, two, "a buffer each");
    toggle(&f, one, 2, "two", cx);
    assert_eq!(shown(&f, two, cx), [(2, "two")]);

    // Edited in the second: its rows follow, the first's stay.
    edit(&b, 0..0, "\n", cx);
    assert_eq!(shown(&f, two, cx), [(3, "two")]);
    assert_eq!(shown(&f, one, cx), [(2, "two")]);

    // One added in the second shows in the first on its line on disk.
    toggle(&f, two, 5, "four", cx);
    assert_eq!(shown(&f, one, cx), [(2, "two"), (4, "four")]);

    // Saved from the second: its rows are the lines on disk, and the
    // first, unchanged, keeps its own.
    save(&b, cx);
    assert_eq!(on_disk(&f, cx), [(3, "two"), (5, "four")]);
    assert_eq!(shown(&f, one, cx), [(2, "two"), (4, "four")]);

    // One set on the first's `one` goes on disk's `one`.
    toggle(&f, one, 1, "one", cx);
    assert_eq!(shown(&f, two, cx), [(2, "one"), (3, "two"), (5, "four")]);
    assert_eq!(on_disk(&f, cx), [(2, "one"), (3, "two"), (5, "four")]);
}
