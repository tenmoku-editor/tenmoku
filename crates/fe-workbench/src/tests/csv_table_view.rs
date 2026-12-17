//! The CSV and TSV table view (`csv_table_view.rs`) in a real workbench, on
//! a paused clock: opened to the side of its file, sorted by header clicks,
//! filtered, following edits, and a double click selecting the field in
//! the text.

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand};
use gpui::{
    Entity, Focusable as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext,
};

use super::csv_opens_as_table::set_open_as_table;
use super::draw;
use super::reassigned_underline::{open, workbench, write};
use crate::{
    Workbench,
    csv_table_view::{CsvTableView, DELAY},
};

/// A header and 5 records; Alice's city holds a comma and a line break.
const PEOPLE: &str = "name,age,city\n\
    Alice,30,\"Paris, France\n(old town)\"\n\
    Bob,10,Berlin\n\
    Natalie,2,Oslo\n\
    Carol,25,Rome\n\
    Dan,7,Lima\n";

/// Each record's line in [`PEOPLE`], Alice's over two.
const PEOPLE_LINES: [u32; 5] = [2, 4, 5, 6, 7];

/// Runs `csv.show_table_to_side` from the focused csv or tsv editor.
fn show_table(cx: &mut VisualTestContext) {
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor").flag("csv"));
    let invocation = Invocation::of("csv.show_table_to_side").unwrap();
    let run = RunCommand(invocation.context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    cx.run_until_parked();
    draw(cx);
}

/// Lets the source's edits rest and the table be read again.
fn rest(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(DELAY);
    cx.run_until_parked();
    draw(cx);
}

/// Opens `name` holding `text`, then its table to the side: the editor and
/// the view.
fn opened<'a>(
    name: &str,
    text: &str,
    cx: &'a mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    Entity<EditorView>,
    Entity<CsvTableView>,
    &'a mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, name, text);
    let (workbench, cx) = workbench(cx);
    set_open_as_table(&workbench, false, cx);
    let editor = open(&workbench, &path, cx);
    show_table(cx);
    let view = table(&workbench, cx);
    (dir, workbench, editor, view, cx)
}

/// The table view open in the window.
fn table(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<CsvTableView> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .find_map(|pane| {
                (pane.read(cx).tabs().iter())
                    .find_map(|tab| tab.item().downcast_ref::<CsvTableView>().cloned())
            })
            .expect("a table view")
    })
}

/// Each pane's tab titles and active tab.
fn layout(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(Vec<String>, usize)> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .map(|pane| {
                let pane = pane.read(cx);
                let titles = (pane.tabs().iter())
                    .map(|tab| tab.item().tab_title(cx).to_string())
                    .collect();
                (titles, pane.active().unwrap())
            })
            .collect()
    })
}

fn rows(view: &Entity<CsvTableView>, cx: &mut VisualTestContext) -> Vec<(u32, Vec<String>)> {
    view.read_with(cx, |view, _| view.shown_rows())
}

/// The shown rows' cells in column `column`.
fn column(view: &Entity<CsvTableView>, column: usize, cx: &mut VisualTestContext) -> Vec<String> {
    (rows(view, cx).into_iter())
        .map(|(_, cells)| cells[column].clone())
        .collect()
}

fn names(view: &Entity<CsvTableView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |view, _| view.column_names())
}

fn count(view: &Entity<CsvTableView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| view.count().to_string())
}

/// Clicks the header of column `column`.
fn click_header(column: usize, cx: &mut VisualTestContext) {
    let selector: &'static str = format!("csv-table-header-{column}").leak();
    let at = cx.debug_bounds(selector).expect("drawn").center();
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
}

/// Types `text` into the view's filter, focused by secondary-f.
fn filter(view: &Entity<CsvTableView>, text: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.focus(&view.focus_handle(cx), cx));
    draw(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-f"
    } else {
        "ctrl-f"
    });
    let field = view.read_with(cx, |view, _| view.filter().clone());
    assert!(
        cx.update(|window, cx| field.focus_handle(cx).is_focused(window)),
        "secondary-f focuses the filter"
    );
    cx.simulate_input(text);
    draw(cx);
}

fn is_focused(handle: impl gpui::Focusable, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| handle.focus_handle(cx).is_focused(window))
}

#[gpui::test]
fn the_view_shows_the_files_records(cx: &mut TestAppContext) {
    let (_dir, workbench, editor, view, cx) = opened("people.csv", PEOPLE, cx);
    assert_eq!(
        layout(&workbench, cx),
        [
            (vec!["people.csv".to_owned()], 0),
            (vec!["people.csv (Table)".to_owned()], 0),
        ]
    );
    assert!(is_focused(view.clone(), cx));
    let source = view.read_with(cx, |view, _| view.source().clone());
    assert_eq!(source, editor.downgrade());

    assert_eq!(names(&view, cx), ["name", "age", "city"]);
    let rows = rows(&view, cx);
    let lines: Vec<u32> = rows.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, PEOPLE_LINES);
    assert_eq!(rows[0].1, ["Alice", "30", "Paris, France\n(old town)"]);
    assert!(rows.iter().all(|(_, cells)| cells.len() == 3), "{rows:?}");
    assert_eq!(count(&view, cx), "5 of 5 rows");

    // Shown again rather than opened twice.
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    show_table(cx);
    assert_eq!(layout(&workbench, cx).len(), 2);
    assert_eq!(layout(&workbench, cx)[1].0.len(), 1);
}

#[gpui::test]
fn sorting_orders_rows_and_leaves_the_file_alone(cx: &mut TestAppContext) {
    let text = "id,code,note\n10,a10,x\n2,a2,y\n,b1,z\n33,,w\n";
    let (_dir, _workbench, editor, view, cx) = opened("codes.csv", text, cx);
    assert_eq!(column(&view, 0, cx), ["10", "2", "", "33"]);

    // A numeric column: 2 before 10, empty cells last both ways.
    click_header(0, cx);
    assert_eq!(column(&view, 0, cx), ["2", "10", "33", ""]);
    click_header(0, cx);
    assert_eq!(column(&view, 0, cx), ["33", "10", "2", ""]);
    // A third click: the file's order.
    click_header(0, cx);
    assert_eq!(column(&view, 0, cx), ["10", "2", "", "33"]);

    // A text column: natural order, a2 before a10.
    click_header(1, cx);
    assert_eq!(column(&view, 1, cx), ["a2", "a10", "b1", ""]);
    let header = cx.update(|window, cx| {
        fe_ui::nodes(window, cx)
            .into_iter()
            .find(|node| node.role == fe_ui::Role::ColumnHeader && node.label.starts_with("code"))
            .map(|node| node.label.to_string())
    });
    assert_eq!(header.as_deref(), Some("code, sorted ascending"));

    let (now, dirty) = editor.read_with(cx, |view, _| {
        (view.model().text().to_string(), view.model().is_dirty())
    });
    assert_eq!(now, text);
    assert!(!dirty);
}

#[gpui::test]
fn filtering_keeps_matching_rows(cx: &mut TestAppContext) {
    let (_dir, _workbench, _editor, view, cx) = opened("people.csv", PEOPLE, cx);
    filter(&view, "ali", cx);
    assert_eq!(column(&view, 0, cx), ["Alice", "Natalie"]);
    assert_eq!(count(&view, cx), "2 of 5 rows");
}

#[gpui::test]
fn edits_reach_the_view(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, view, cx) = opened("people.csv", PEOPLE, cx);
    click_header(1, cx);
    filter(&view, "ali", cx);
    assert_eq!(column(&view, 0, cx), ["Natalie", "Alice"]);

    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    editor.update(cx, |view, _| {
        let end = view.model().text().len();
        view.model_mut().set_cursor(end);
    });
    cx.simulate_input("Alina,12,Kyiv\n");
    draw(cx);
    // Within the delay, the table is as it was.
    assert_eq!(column(&view, 0, cx), ["Natalie", "Alice"]);

    rest(cx);
    assert_eq!(column(&view, 0, cx), ["Natalie", "Alina", "Alice"]);
    assert_eq!(count(&view, cx), "3 of 6 rows");
    let version = editor.read_with(cx, |view, _| view.model().buffer().version());
    assert_eq!(
        view.read_with(cx, |view, _| view.shown_version()),
        Some(version)
    );
}

#[gpui::test]
fn a_double_click_selects_the_field_in_the_text(cx: &mut TestAppContext) {
    let (_dir, _workbench, editor, _view, cx) = opened("people.csv", PEOPLE, cx);
    // Row 3 is Natalie's; its name cell is column 0.
    let at = cx
        .debug_bounds("csv-table-cell-2-0")
        .expect("drawn")
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.simulate_event(MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    cx.run_until_parked();
    draw(cx);

    let start = PEOPLE.find("Natalie").unwrap();
    let selected = editor.read_with(cx, |view, _| view.model().primary_selection().range);
    assert_eq!(selected, start..start + "Natalie".len());
    assert!(is_focused(editor.clone(), cx), "the source is focused");
}

#[gpui::test]
fn a_tsv_file_works_too(cx: &mut TestAppContext) {
    let tsv = PEOPLE
        .replace("Paris, France", "Paris; France")
        .replace(',', "\t");
    let tsv = tsv.replace("Paris; France", "Paris, France");
    let (_dir, workbench, _editor, view, cx) = opened("people.tsv", &tsv, cx);
    assert_eq!(layout(&workbench, cx)[1].0, ["people.tsv (Table)"]);
    assert_eq!(names(&view, cx), ["name", "age", "city"]);
    let rows = rows(&view, cx);
    let lines: Vec<u32> = rows.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, PEOPLE_LINES);
    assert_eq!(rows[0].1, ["Alice", "30", "Paris, France\n(old town)"]);
    click_header(1, cx);
    assert_eq!(
        column(&view, 0, cx),
        ["Natalie", "Dan", "Bob", "Carol", "Alice"]
    );
}
