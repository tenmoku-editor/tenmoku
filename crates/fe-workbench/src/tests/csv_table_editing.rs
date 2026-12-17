//! A csv or tsv table shown in its tab's place edits its cells into the
//! text (`csv_table_view.rs`): a cell's edit replaces its field's bytes,
//! quoted as needed, as one user edit of the file, which the table's undo
//! and redo keys undo and redo. A read-only file's cells, and a field with
//! a line break, are edited in the text.

use std::fs;

use fe_gpui::EditorView;
use fe_ui::{DataTable, DataTableEvent, TextFieldEvent};
use gpui::{Entity, Focusable as _, Keystroke, TestAppContext, VisualTestContext};
use kiln_shell::PaneItem as _;

use super::{draw, reassigned_underline::settle};
use crate::{
    Pane, Workbench,
    csv_table_view::{CsvRows, CsvTableView},
    workbench_commands::markdown_preview_buttons_tests::{active_editor, is_focused, opened, pane},
};

/// A header and five records.
const PEOPLE: &str = "name,age\nAlice,30\nBob,10\nCarol,25\nDave,41\nEve,7\n";

/// What a csv tab opened as its table shows.
struct Shown {
    pane: Entity<Pane>,
    editor: Entity<EditorView>,
    view: Entity<CsvTableView>,
    grid: Entity<DataTable<CsvRows>>,
}

/// Opens `name` holding `text`, which opens as its table, read.
fn open<'a>(
    name: &str,
    text: &str,
    cx: &'a mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    Shown,
    &'a mut VisualTestContext,
) {
    let (dir, workbench, cx) = opened(&[(name, text)], cx);
    settle(cx);
    let shown = shown(&workbench, cx);
    (dir, workbench, shown, cx)
}

/// Writes `name` holding `text` in the workbench's root and opens it in
/// the active pane, as its table, read.
fn open_file(
    workbench: &Entity<Workbench>,
    name: &str,
    text: &str,
    cx: &mut VisualTestContext,
) -> Shown {
    let path = workbench.read_with(cx, |workbench, _| workbench.root().unwrap().join(name));
    fs::write(&path, text).unwrap();
    let pane = pane(workbench, cx);
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
    settle(cx);
    shown(workbench, cx)
}

/// The active tab, its table shown in its place.
fn shown(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Shown {
    let pane = pane(workbench, cx);
    let view = pane.read_with(cx, |pane, _| {
        pane.tabs()[pane.active().unwrap()].table().cloned()
    });
    let view = view.expect("the table shows in the tab");
    let grid = view.read_with(cx, |view, _| view.table().clone());
    Shown {
        editor: active_editor(workbench, cx),
        pane,
        view,
        grid,
    }
}

/// `editor`'s buffer's text: edits in another view of it included.
fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().buffer().text().to_string())
}

fn dirty(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> bool {
    pane.read_with(cx, |pane, cx| {
        pane.tabs()[pane.active().unwrap()].item().is_dirty(cx)
    })
}

/// Focuses the grid's cell at `cell`.
fn focus_cell(shown: &Shown, cell: (usize, usize), cx: &mut VisualTestContext) {
    let grid = &shown.grid;
    cx.update(|window, cx| window.focus(&grid.focus_handle(cx), cx));
    grid.update(cx, |grid, cx| grid.set_focused_cell(Some(cell), cx));
    draw(cx);
}

/// Edits the cell at `cell` as a user does: F2, `value` typed over its
/// text, Enter.
fn edit(shown: &Shown, cell: (usize, usize), value: &str, cx: &mut VisualTestContext) {
    edit_then(shown, cell, value, "enter", cx);
}

/// [`edit`], committed with `key`.
fn edit_then(
    shown: &Shown,
    cell: (usize, usize),
    value: &str,
    key: &str,
    cx: &mut VisualTestContext,
) {
    focus_cell(shown, cell, cx);
    cx.simulate_keystrokes("f2");
    draw(cx);
    cx.simulate_input(value);
    cx.simulate_keystrokes(key);
    draw(cx);
}

/// The grid sending an edit of the cell at `cell` to `value`, as its
/// editor's commit does: for a value a field can't be typed with.
fn send_edit(
    shown: &Shown,
    (row, column): (usize, usize),
    value: &str,
    cx: &mut VisualTestContext,
) {
    shown.grid.update(cx, |_, cx| {
        cx.emit(DataTableEvent::CellEdited {
            row,
            column,
            text: value.to_owned().into(),
        })
    });
    draw(cx);
}

/// The shown rows' cells.
fn cells(view: &Entity<CsvTableView>, cx: &mut VisualTestContext) -> Vec<Vec<String>> {
    let rows = view.read_with(cx, |view, _| view.shown_rows());
    rows.into_iter().map(|(_, cells)| cells).collect()
}

/// The status bar's texts.
fn status(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    workbench.read_with(cx, |workbench, cx| {
        let items = workbench.status_bar().read(cx).items(cx);
        items.iter().map(|item| item.text.to_string()).collect()
    })
}

const CHANGED: &str = "The field changed in the text; edit it again";

/// A split of the shown file's editor: another view of its buffer.
fn split_of(shown: &Shown, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let editor = &shown.editor;
    let split = cx.update(|window, cx| editor.update(cx, |editor, cx| editor.split(window, cx)));
    split.expect("a split of the editor")
}

/// Replaces `range` with `typed` in `split`, as typing there does.
fn type_in(
    split: &Entity<EditorView>,
    range: std::ops::Range<usize>,
    typed: &str,
    cx: &mut VisualTestContext,
) {
    split.update(cx, |split, cx| {
        split.edit_and_reveal(|_| vec![(range, typed.to_owned())], cx);
    });
    draw(cx);
}

/// Whether the status bar says an edit was refused.
fn refused(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    status(workbench, cx).iter().any(|said| said == CHANGED)
}

/// The grid's focused cell.
fn focused(shown: &Shown, cx: &mut VisualTestContext) -> Option<(usize, usize)> {
    shown.grid.read_with(cx, |grid, _| grid.focused_cell())
}

#[gpui::test]
fn editing_a_cell_writes_its_field(cx: &mut TestAppContext) {
    let (dir, _workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    assert!(!dirty(&shown.pane, cx));

    // Row 2's name: Bob.
    edit(&shown, (1, 0), "Zoë", cx);
    let edited = PEOPLE.replace("Bob,10", "Zoë,10");
    assert_eq!(text(&shown.editor, cx), edited, "that field only");
    assert!(dirty(&shown.pane, cx));
    let grid = shown.grid.clone();
    assert_eq!(
        grid.read_with(cx, |grid, _| grid.focused_cell()),
        Some((2, 0))
    );
    assert!(is_focused(&grid, cx));
    assert_eq!(
        cells(&shown.view, cx)[1],
        ["Zoë", "10"],
        "read again at once"
    );

    // Undone and redone from the table.
    cx.simulate_keystrokes("secondary-z");
    draw(cx);
    assert_eq!(text(&shown.editor, cx), PEOPLE, "the exact bytes");
    assert!(!dirty(&shown.pane, cx));
    assert!(is_focused(&grid, cx));
    cx.simulate_keystrokes("secondary-shift-z");
    draw(cx);
    assert_eq!(text(&shown.editor, cx), edited);
    settle(cx);
    assert_eq!(
        cells(&shown.view, cx)[1],
        ["Zoë", "10"],
        "the table follows"
    );

    // Saved.
    cx.simulate_keystrokes("secondary-s");
    draw(cx);
    let saved = fs::read_to_string(dir.path().join("people.csv")).unwrap();
    assert_eq!(saved, edited);
    assert!(!dirty(&shown.pane, cx));
}

#[gpui::test]
fn values_are_quoted_as_needed(cx: &mut TestAppContext) {
    let text = "name,note\nx,\"y\"\nz,w\n";
    let (_dir, workbench, shown, cx) = open("notes.csv", text, cx);
    edit(&shown, (0, 0), "a,b", cx);
    edit(&shown, (1, 0), "say \"hi\"", cx);
    edit(&shown, (0, 1), "plain", cx);
    edit(&shown, (1, 1), "v", cx);
    assert_eq!(
        self::text(&shown.editor, cx),
        "name,note\n\"a,b\",\"plain\"\n\"say \"\"hi\"\"\",v\n",
        "a field that was quoted stays quoted"
    );
    assert_eq!(cells(&shown.view, cx)[1], ["say \"hi\"", "v"]);

    // In a tsv file, a tab is quoted; a comma isn't.
    let tsv = open_file(&workbench, "a.tsv", "a\tb\n1\t2\n", cx);
    send_edit(&tsv, (0, 0), "x\ty", cx);
    send_edit(&tsv, (0, 1), "p,q", cx);
    assert_eq!(self::text(&tsv.editor, cx), "a\tb\n\"x\ty\"\tp,q\n");
}

#[gpui::test]
fn a_cell_past_a_short_record_adds_its_separators(cx: &mut TestAppContext) {
    let (dir, workbench, shown, cx) = open("short.csv", "a,b,c\n1\n", cx);
    edit(&shown, (0, 2), "x", cx);
    assert_eq!(text(&shown.editor, cx), "a,b,c\n1,,x\n");
    assert_eq!(cells(&shown.view, cx), [["1", "", "x"]]);

    // Before a CRLF.
    let shown = open_file(&workbench, "crlf.csv", "a,b\r\n1\r\n", cx);
    edit(&shown, (0, 1), "y", cx);
    assert_eq!(text(&shown.editor, cx), "a,b\n1,y\n");
    cx.simulate_keystrokes("secondary-s");
    draw(cx);
    let saved = fs::read_to_string(dir.path().join("crlf.csv")).unwrap();
    assert_eq!(saved, "a,b\r\n1,y\r\n", "its line endings kept");
}

#[gpui::test]
fn sorted_and_filtered_rows_edit_their_own_record(cx: &mut TestAppContext) {
    let (_dir, _workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    // By name, descending, keeping the names with an `a`.
    for _ in 0..2 {
        shown
            .grid
            .update(cx, |_, cx| cx.emit(DataTableEvent::HeaderClicked(0)));
    }
    let filter = shown.view.read_with(cx, |view, _| view.filter().clone());
    filter.update(cx, |filter, cx| {
        filter.set_value("a", cx);
        cx.emit(TextFieldEvent::Changed);
    });
    draw(cx);
    let names: Vec<_> = (cells(&shown.view, cx).into_iter())
        .map(|cells| cells[0].clone())
        .collect();
    assert_eq!(names, ["Dave", "Carol", "Alice"]);

    // Dave's age.
    edit(&shown, (0, 1), "42", cx);
    assert_eq!(
        text(&shown.editor, cx),
        PEOPLE.replace("Dave,41", "Dave,42")
    );

    // An edit the filter then hides, committed with Tab: the focus stays
    // on its row.
    edit_then(&shown, (1, 0), "Bob", "tab", cx);
    assert_eq!(
        text(&shown.editor, cx),
        PEOPLE.replace("Dave,41", "Dave,42").replace("Carol", "Bob")
    );
    let names: Vec<_> = (cells(&shown.view, cx).into_iter())
        .map(|cells| cells[0].clone())
        .collect();
    assert_eq!(names, ["Dave", "Alice"]);
    let grid = shown.grid.clone();
    assert_eq!(
        grid.read_with(cx, |grid, _| grid.focused_cell()),
        Some((1, 1))
    );
}

#[gpui::test]
fn an_edit_after_the_text_changed_lands_on_its_field(cx: &mut TestAppContext) {
    let (_dir, workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    let split = split_of(&shown, cx);
    let type_in_split = |at: usize, delete: usize, typed: &str, cx: &mut VisualTestContext| {
        type_in(&split, at..at + delete, typed, cx)
    };

    // A record typed in before Carol's, after the table was read.
    let carol = PEOPLE.find("Carol").unwrap();
    type_in_split(carol, 0, "Zed,99\n", cx);
    assert_eq!(cells(&shown.view, cx)[2][0], "Carol", "not read again yet");
    edit(&shown, (2, 0), "Cara", cx);
    let now = PEOPLE.replace("Carol", "Zed,99\nCara");
    assert_eq!(text(&shown.editor, cx), now);
    settle(cx);
    assert_eq!(cells(&shown.view, cx)[4][0], "Dave");
    assert_eq!(focused(&shown, cx), Some((4, 0)), "on Dave's, below Cara's");

    // Dave's record deleted there: his name's edit is refused.
    settle(cx);
    let dave = now.find("Dave").unwrap();
    type_in_split(dave, "Dave,41\n".len(), "", cx);
    edit(&shown, (4, 0), "David", cx);
    let after = now.replace("Dave,41\n", "");
    assert_eq!(text(&shown.editor, cx), after, "not written");
    assert!(refused(&workbench, cx), "{:?}", status(&workbench, cx));
}

#[gpui::test]
fn a_quoted_field_moved_past_the_old_text_stays_quoted(cx: &mut TestAppContext) {
    let text = "name,note\nAl,\"q\"\n";
    let (_dir, workbench, shown, cx) = open("notes.csv", text, cx);
    let split = split_of(&shown, cx);
    // Records typed in before Al's, many times the text's length.
    let many = "x,y\n".repeat(100);
    let al = text.find("Al").unwrap();
    type_in(&split, al..al, &many, cx);
    edit(&shown, (0, 1), "r", cx);
    let now = format!("name,note\n{many}Al,\"r\"\n");
    assert_eq!(self::text(&shown.editor, cx), now);
    assert!(!refused(&workbench, cx));
}

#[gpui::test]
fn deleted_records_refuse_their_empty_and_missing_cells(cx: &mut TestAppContext) {
    // A record of an empty field and another.
    let text = "a,b\n,1\nBob,2\n";
    let (_dir, workbench, shown, cx) = open("empty.csv", text, cx);
    let split = split_of(&shown, cx);
    let at = text.find(",1").unwrap();
    type_in(&split, at..at + ",1\n".len(), "", cx);
    edit(&shown, (0, 0), "X", cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b\nBob,2\n", "not written");
    assert!(refused(&workbench, cx));

    // A blank record.
    let text = "a,b\n\nBob,2\n";
    let shown = open_file(&workbench, "blank.csv", text, cx);
    let split = split_of(&shown, cx);
    type_in(&split, 4..5, "", cx);
    edit(&shown, (0, 0), "X", cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b\nBob,2\n", "not written");

    // The last record, with no line ending: a missing cell.
    let text = "a,b,c\n1\n2";
    let shown = open_file(&workbench, "end.csv", text, cx);
    let split = split_of(&shown, cx);
    type_in(&split, text.len() - 2..text.len(), "", cx);
    edit(&shown, (1, 2), "X", cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b,c\n1", "not written");
}

#[gpui::test]
fn missing_cells_follow_the_fields_the_record_has_now(cx: &mut TestAppContext) {
    // A field typed at the record's end there: the third cell is the next.
    let text = "a,b,c\n1\n";
    let (_dir, workbench, shown, cx) = open("split.csv", text, cx);
    let split = split_of(&shown, cx);
    type_in(&split, 7..7, ",y", cx);
    edit(&shown, (0, 2), "z", cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b,c\n1,y,z\n");

    // The second cell, which the record now has: refused.
    let shown = open_file(&workbench, "taken.csv", text, cx);
    let split = split_of(&shown, cx);
    type_in(&split, 7..7, ",y", cx);
    edit(&shown, (0, 1), "z", cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b,c\n1,y\n", "not written");
    assert!(refused(&workbench, cx));

    // The line ending after it deleted there: one record with the next.
    let text = "a,b,c\n1\nBob,2,3\n";
    let shown = open_file(&workbench, "merged.csv", text, cx);
    let split = split_of(&shown, cx);
    type_in(&split, 7..8, "", cx);
    let merged = "a,b,c\n1Bob,2,3\n";
    for (column, value) in [(2, "z"), (0, "9")] {
        edit(&shown, (0, column), value, cx);
        assert_eq!(
            self::text(&shown.editor, cx),
            merged,
            "column {column} not written"
        );
    }
    assert!(refused(&workbench, cx));

    // Two cells committed before the table is read again.
    let text = "a,b,c\n1\n";
    let shown = open_file(&workbench, "quick.csv", text, cx);
    shown.grid.update(cx, |_, cx| {
        for (column, value) in [(1, "p"), (2, "q")] {
            cx.emit(DataTableEvent::CellEdited {
                row: 0,
                column,
                text: value.into(),
            });
        }
    });
    draw(cx);
    assert_eq!(self::text(&shown.editor, cx), "a,b,c\n1,p,q\n");
}

#[gpui::test]
fn a_read_while_a_cell_is_edited_waits_for_the_edit(cx: &mut TestAppContext) {
    let (_dir, _workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    // A record typed above Bob's in the text, read again after the delay.
    let alice = PEOPLE.find("Alice").unwrap();
    shown.editor.update(cx, |editor, cx| {
        editor.model_mut().set_cursor(alice);
        editor.model_mut().insert("Ann,5\n");
        cx.notify();
    });
    draw(cx);

    // Bob's name being edited as the read lands.
    focus_cell(&shown, (1, 0), cx);
    cx.simulate_keystrokes("f2");
    draw(cx);
    cx.simulate_input("Rob");
    cx.executor().advance_clock(crate::csv_table_view::DELAY);
    cx.run_until_parked();
    draw(cx);
    assert_eq!(cells(&shown.view, cx)[1][0], "Bob", "held");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let now = PEOPLE
        .replace("Alice", "Ann,5\nAlice")
        .replace("Bob", "Rob");
    assert_eq!(text(&shown.editor, cx), now);
    let names: Vec<_> = (cells(&shown.view, cx).into_iter())
        .map(|cells| cells[0].clone())
        .collect();
    assert_eq!(names, ["Ann", "Alice", "Rob", "Carol", "Dave", "Eve"]);
    assert_eq!(focused(&shown, cx), Some((3, 0)), "on Carol's, below Rob's");
}

#[gpui::test]
fn a_read_before_a_typed_edit_is_drawn_waits_for_it(cx: &mut TestAppContext) {
    let (_dir, _workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    let alice = PEOPLE.find("Alice").unwrap();
    shown.editor.update(cx, |editor, cx| {
        editor.model_mut().set_cursor(alice);
        editor.model_mut().insert("Ann,5\n");
        cx.notify();
    });
    draw(cx);
    focus_cell(&shown, (1, 0), cx);

    // Typing opens Bob's field; the read lands before it's drawn (a test
    // draws at the end of each update).
    let view = shown.view.clone();
    cx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("R").unwrap(), cx);
        view.update(cx, |view, cx| view.read_now(cx));
    });
    draw(cx);
    assert_eq!(cells(&shown.view, cx)[1][0], "Bob", "held");
    cx.simulate_input("ob");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let now = PEOPLE
        .replace("Alice", "Ann,5\nAlice")
        .replace("Bob", "Rob");
    assert_eq!(text(&shown.editor, cx), now);
    assert_eq!(cells(&shown.view, cx)[2][0], "Rob");
}

#[gpui::test]
fn a_read_only_source_is_not_edited(cx: &mut TestAppContext) {
    let (_dir, _workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    assert_eq!(cx.debug_bounds("csv-table-read-only"), None);
    shown
        .editor
        .update(cx, |editor, cx| editor.set_read_only(true, cx));
    settle(cx);

    focus_cell(&shown, (1, 0), cx);
    cx.simulate_keystrokes("f2");
    draw(cx);
    cx.simulate_input("Zoë");
    draw(cx);
    // A commit anyway, as one sent before the source turned read-only.
    send_edit(&shown, (1, 0), "Zoë", cx);
    cx.simulate_keystrokes("secondary-z");
    draw(cx);
    assert_eq!(text(&shown.editor, cx), PEOPLE);
    assert!(!dirty(&shown.pane, cx));
    assert!(
        cx.debug_bounds("csv-table-read-only").is_some(),
        "the toolbar says so"
    );
    let toolbar = cx.debug_bounds("csv-table-count").unwrap();
    let note = cx.debug_bounds("csv-table-read-only").unwrap();
    assert!(note.left() >= toolbar.right(), "after the count");

    // Writable again: edited.
    shown
        .editor
        .update(cx, |editor, cx| editor.set_read_only(false, cx));
    settle(cx);
    assert_eq!(cx.debug_bounds("csv-table-read-only"), None);
    edit(&shown, (1, 0), "Zoë", cx);
    assert_eq!(text(&shown.editor, cx), PEOPLE.replace("Bob", "Zoë"));
}

#[gpui::test]
fn multi_line_fields_are_edited_in_the_text(cx: &mut TestAppContext) {
    let text = "name,note\nAlice,\"two\nlines\"\nBob,x\n";
    let (_dir, workbench, shown, cx) = open("notes.csv", text, cx);
    let grid = shown.grid.clone();
    let editable = |cell: (usize, usize), cx: &mut VisualTestContext| {
        grid.read_with(cx, |grid, _| {
            fe_ui::TableModel::editable(grid.model(), cell.0, cell.1)
        })
    };
    assert!(!editable((0, 1), cx), "a line break");
    assert!(editable((0, 0), cx) && editable((1, 1), cx));

    // F2 and typing leave it alone; Enter shows it in the text.
    focus_cell(&shown, (0, 1), cx);
    cx.simulate_keystrokes("f2");
    cx.simulate_input("z");
    draw(cx);
    assert_eq!(self::text(&shown.editor, cx), text);
    assert!(is_focused(&grid, cx));
    cx.simulate_keystrokes("enter");
    settle(cx);
    let pane = shown.pane.clone();
    assert_eq!(
        pane.read_with(cx, |pane, _| pane.tabs()[0].table().cloned()),
        None,
        "the text shows"
    );
    assert_eq!(active_editor(&workbench, cx), shown.editor);
    assert!(is_focused(&shown.editor, cx));
    let field = text.find("\"two").unwrap();
    let selected =
        (shown.editor).read_with(cx, |editor, _| editor.model().primary_selection().range);
    assert_eq!(selected, field..field + "\"two\nlines\"".len());
}

#[gpui::test]
fn the_side_view_stays_read_only(cx: &mut TestAppContext) {
    let (_dir, workbench, shown, cx) = open("people.csv", PEOPLE, cx);
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| workbench.open_csv_table(window, cx))
    });
    settle(cx);
    let side = workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter()).find_map(|pane| {
            (pane.read(cx).tabs().iter())
                .find_map(|tab| tab.item().downcast_ref::<CsvTableView>().cloned())
        })
    });
    let side = side.expect("the table to the side");
    let grid = side.read_with(cx, |view, _| view.table().clone());
    let editable = grid.read_with(cx, |grid, _| {
        fe_ui::TableModel::editable(grid.model(), 1, 0)
    });
    assert!(!editable);
    let side = Shown {
        pane: shown.pane.clone(),
        editor: shown.editor.clone(),
        view: side,
        grid,
    };
    send_edit(&side, (1, 0), "Zoë", cx);
    assert_eq!(text(&shown.editor, cx), PEOPLE);
    // The table in the tab's place still edits.
    edit(&shown, (1, 0), "Zoë", cx);
    assert_eq!(text(&shown.editor, cx), PEOPLE.replace("Bob", "Zoë"));
}
