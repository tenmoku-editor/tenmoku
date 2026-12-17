//! CSV and TSV table mode (`csv_table.rs`) in a real workbench, on a paused
//! clock: columns lined up with virtual padding, the header pinned, the
//! text untouched.

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};

use super::csv_opens_as_table::set_open_as_table;
use super::reassigned_underline::{open, settle, write};
use super::{draw, toasts};
use crate::Workbench;

/// [`super::reassigned_underline::workbench`], csv files opening as text.
fn workbench(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (workbench, cx) = super::reassigned_underline::workbench(cx);
    set_open_as_table(&workbench, false, cx);
    (workbench, cx)
}

/// Where the last frame drew the caret at `offset`, from the left.
fn x(editor: &Entity<EditorView>, offset: usize, cx: &mut VisualTestContext) -> f32 {
    let bounds = editor.update(cx, |view, _| view.caret_bounds_at(offset));
    f32::from(bounds.expect("laid out").left())
}

/// Where each row's field after its first `separator` starts.
fn second_fields(
    editor: &Entity<EditorView>,
    separator: char,
    cx: &mut VisualTestContext,
) -> Vec<f32> {
    let text = editor.read_with(cx, |view, _| view.model().text().to_string());
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if let Some(comma) = line.find(separator) {
            starts.push(at + comma + 1);
        }
        at += line.len();
    }
    starts
        .into_iter()
        .map(|offset| x(editor, offset, cx))
        .collect()
}

/// Whether every value is within a hair of the first.
fn lined_up(xs: &[f32]) -> bool {
    xs.iter().all(|x| (x - xs[0]).abs() < 0.01)
}

fn padding(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<(usize, u32)> {
    editor.read_with(cx, |view, _| view.virtual_padding())
}

/// Whether the focused editor's key context has the `csv` flag.
fn flagged(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| (window.context_stack().iter()).any(|context| context.contains("csv")))
}

/// Runs `csv.toggle_table_mode` from the focused csv editor, and lets the
/// table be worked out.
fn toggle(cx: &mut VisualTestContext) {
    toggle_within_the_rest(cx);
    settle(cx);
}

/// [`toggle`], drawn but with the clock still, so the rest isn't over.
fn toggle_within_the_rest(cx: &mut VisualTestContext) {
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor").flag("csv"));
    let invocation = Invocation::of("csv.toggle_table_mode").unwrap();
    let run = RunCommand(invocation.context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

const TABLE: &str = "id,name\n1,Alexandra\n22,Bo\n";

#[gpui::test]
fn a_csv_file_lines_up_its_columns_and_saves_only_the_typed_text(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.csv", TABLE);
    let (_workbench, cx) = workbench(cx);
    let editor = open(&_workbench, &path, cx);
    assert!(flagged(cx));
    let xs = second_fields(&editor, ',', cx);
    assert!(lined_up(&xs), "{xs:?}");
    // `1` is one column short of `id` and `22`.
    assert_eq!(padding(&editor, cx), [(TABLE.find("1,").unwrap() + 1, 1)]);

    // Typed into `1`: the padding follows the text until the edits rest,
    // then the column is lined up again.
    let after_one = TABLE.find("1,").unwrap() + 1;
    editor.update(cx, |view, _| view.model_mut().set_cursor(after_one));
    cx.simulate_input("234");
    let typed = "id,name\n1234,Alexandra\n22,Bo\n";
    assert_eq!(
        editor.read_with(cx, |view, _| view.model().text().to_string()),
        typed
    );
    settle(cx);
    let xs = second_fields(&editor, ',', cx);
    assert!(lined_up(&xs), "{xs:?}");
    assert_eq!(
        padding(&editor, cx),
        [
            (typed.find(",name").unwrap(), 2),
            (typed.find(",Bo").unwrap(), 2)
        ]
    );

    // Saved: the bytes typed, no padding.
    let saved = cx.update(|window, cx| editor.update(cx, |view, cx| view.save(window, cx)));
    cx.run_until_parked();
    drop(saved);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), typed);
    assert!(!editor.read_with(cx, |view, _| view.model().is_dirty()));
}

#[gpui::test]
fn the_header_pins_and_the_toggle_clears_and_restores_the_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut text = String::from("name,size\n");
    for n in 0..300 {
        text.push_str(&format!("file_{n},{n}\n"));
    }
    let path = write(&dir, "a.csv", &text);
    let (workbench, cx) = workbench(cx);
    cx.simulate_resize(size(px(800.), px(400.)));
    let editor = open(&workbench, &path, cx);
    let shown = padding(&editor, cx);
    assert!(!shown.is_empty());

    editor.update(cx, |view, cx| view.set_scroll_top(100., cx));
    settle(cx);
    let pinned = |cx: &mut VisualTestContext| -> Vec<u32> {
        editor.read_with(cx, |view, _| {
            (view.drawn_sticky_rows().iter())
                .map(|row| row.buffer_row)
                .collect()
        })
    };
    assert_eq!(pinned(cx), [0]);

    toggle(cx);
    assert_eq!(padding(&editor, cx), []);
    assert_eq!(pinned(cx), Vec::<u32>::new());
    assert!(flagged(cx), "still csv, so it can be turned back on");

    toggle(cx);
    assert_eq!(padding(&editor, cx), shown);
    assert_eq!(pinned(cx), [0]);
}

#[gpui::test]
fn a_tsv_file_lines_up_its_tabs(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.tsv", "a\tx\nabcdef\ty\nabcdefghij\tz\n");
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert!(flagged(cx));
    assert!(!padding(&editor, cx).is_empty());
    let xs = second_fields(&editor, '\t', cx);
    assert!(lined_up(&xs), "{xs:?}");
}

#[gpui::test]
fn a_file_over_the_record_limit_gets_no_table_and_says_so_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut text = String::from("id,name\n");
    for n in 0..60_000 {
        text.push_str(&format!("{n},x\n"));
    }
    let path = write(&dir, "a.csv", &text);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert!(flagged(cx));
    assert_eq!(padding(&editor, cx), []);
    let said = "Table mode is off for files this large";
    assert_eq!(toasts(&workbench, cx), [said]);

    // Edited and worked out again: not said a second time.
    editor.update(cx, |view, cx| {
        view.model_mut().set_cursor(0);
        view.model_mut().insert("#");
        cx.notify();
    });
    settle(cx);
    assert_eq!(padding(&editor, cx), []);
    assert_eq!(toasts(&workbench, cx), [said]);
}

#[gpui::test]
fn a_text_file_gets_no_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "a.txt", TABLE);
    let (workbench, cx) = workbench(cx);
    let editor = open(&workbench, &path, cx);
    assert!(!flagged(cx));
    assert_eq!(padding(&editor, cx), []);
    let xs = second_fields(&editor, ',', cx);
    assert!(!lined_up(&xs), "{xs:?}");
}

/// Changes undone before the rest is over leave nothing behind: table mode
/// turned off, on and off again, and a text editor set to csv and back.
#[gpui::test]
fn changes_undone_within_the_rest_leave_no_table(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let csv_path = write(&dir, "a.csv", TABLE);
    let text_path = write(&dir, "b.txt", TABLE);
    let (workbench, cx) = workbench(cx);
    let csv = open(&workbench, &csv_path, cx);
    assert!(!padding(&csv, cx).is_empty());
    for _ in 0..3 {
        toggle_within_the_rest(cx);
    }
    settle(cx);
    assert_eq!(padding(&csv, cx), []);

    let text = open(&workbench, &text_path, cx);
    text.update(cx, |view, cx| view.set_language(Some("csv"), cx));
    draw(cx);
    assert!(flagged(cx));
    text.update(cx, |view, cx| view.set_language(None, cx));
    draw(cx);
    assert!(!flagged(cx));
    settle(cx);
    assert!(!flagged(cx));
    assert_eq!(padding(&text, cx), []);
}
