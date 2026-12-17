//! A csv or tsv tab's table buttons, as the Markdown tab's preview buttons
//! (`markdown_preview_buttons_tests.rs`): `csv-toggle` swaps the tab's
//! editor for its table view (`csv_table_view.rs`) in the same tab and
//! back, and `csv-side` opens the table to the side. `csv.toggle_table`
//! runs from the editor and from the table shown in its place, which
//! carries the `csv_table` key context.

use std::{fs, path::Path};

use fe_command::{ContextFrame, Source};
use fe_editor::EditorModel;
use fe_gpui::{EditorTheme, EditorView};
use fe_ui::Icon;
use gpui::{AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln_shell::PaneView as _;

use super::{
    csv_opens_as_table::set_open_as_table, draw, reassigned_underline::settle, reload_settings,
    run_command_in_frames,
};
use crate::{
    Pane, Workbench,
    csv_table_view::CsvTableView,
    workbench_commands::markdown_preview_buttons_tests::{
        STANDARD, activate, active_editor, button, click, icon, is_focused, last_run, pane, panes,
        run_in, strip, tooltip,
    },
};

/// A header and two records.
const PEOPLE: &str = "name,age\nAlice,30\nBob,10\n";

const TABLE: [&str; 2] = ["csv-toggle", "csv-side"];

/// [`markdown_preview_buttons_tests::opened`], with csv and tsv files
/// opening as text.
///
/// [`markdown_preview_buttons_tests::opened`]: crate::workbench_commands::markdown_preview_buttons_tests::opened
fn opened<'a>(
    files: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Workbench>,
    &'a mut VisualTestContext,
) {
    let (dir, workbench, cx) =
        crate::workbench_commands::markdown_preview_buttons_tests::opened(&[], cx);
    set_open_as_table(&workbench, false, cx);
    let pane = pane(&workbench, cx);
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
        let path = root(&workbench, cx).join(name);
        cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        draw(cx);
    }
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    (dir, workbench, cx)
}

/// The table view shown in the place of `pane`'s active tab's editor.
fn in_place(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> Option<Entity<CsvTableView>> {
    pane.read_with(cx, |pane, _| {
        pane.tabs()[pane.active().unwrap()].table().cloned()
    })
}

/// The tab count, and the active tab's title and dirty mark.
fn tab(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> (usize, String, bool) {
    pane.read_with(cx, |pane, cx| {
        let tab = &pane.tabs()[pane.active().unwrap()];
        (
            pane.tabs().len(),
            tab.item().tab_title(cx).to_string(),
            tab.item().is_dirty(cx),
        )
    })
}

fn text(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    editor.read_with(cx, |editor, _| editor.model().text().to_string())
}

fn selected(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> std::ops::Range<usize> {
    editor.read_with(cx, |editor, _| editor.model().primary_selection().range)
}

/// Runs `csv.toggle_table` as a key would in `frame` within the
/// workbench.
fn toggle_in(frame: ContextFrame, cx: &mut VisualTestContext) {
    let frames = [ContextFrame::new("workbench"), frame];
    run_command_in_frames("csv.toggle_table", frames, cx);
    settle(cx);
}

/// A csv or tsv editor's frame.
fn csv_editor() -> ContextFrame {
    ContextFrame::new("editor").flag("csv")
}

/// Clicks `csv-toggle` and lets the table be read.
fn click_toggle(cx: &mut VisualTestContext) {
    click("csv-toggle", cx);
    settle(cx);
}

/// The workbench's root folder.
fn root(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> std::path::PathBuf {
    workbench.read_with(cx, |workbench, _| workbench.root().unwrap().to_owned())
}

#[gpui::test]
fn a_csv_tab_has_the_table_buttons(cx: &mut TestAppContext) {
    let files = [
        ("a.txt", "a\n"),
        ("README.md", "# Readme\n"),
        ("b.tsv", "x\ty\n1\t2\n"),
        ("a.csv", PEOPLE),
    ];
    let (_dir, workbench, cx) = opened(&files, cx);
    settle(cx);
    let pane = pane(&workbench, cx);
    let shown = [&TABLE[..], &STANDARD[..]].concat();

    // a.csv: the toggle and the side button, before the split buttons.
    assert_eq!(strip(&pane, cx), shown);
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Table));
    assert_eq!(icon(&pane, "csv-side", cx), Some(Icon::PanelRightOpen));
    let bounds: Vec<_> = (TABLE.iter().chain(&STANDARD))
        .map(|id| button(id, cx).unwrap_or_else(|| panic!("{id}")))
        .collect();
    for pair in bounds.windows(2) {
        assert!(pair[0].right() <= pair[1].left(), "{bounds:?}");
    }
    let tips = TABLE.map(|id| tooltip(&pane, id, cx));
    assert_eq!(
        tips,
        [
            Some("Show Table".to_owned()),
            Some("Open Table to the Side".to_owned())
        ]
    );

    // b.tsv has them too.
    activate(&pane, 2, cx);
    assert_eq!(strip(&pane, cx), shown);
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Table));

    // a.txt has only the standard three, and the command leaves it alone.
    activate(&pane, 0, cx);
    assert_eq!(strip(&pane, cx), STANDARD);
    for id in TABLE {
        assert_eq!(button(id, cx), None, "{id}");
    }
    toggle_in(csv_editor(), cx);
    assert_eq!(in_place(&pane, cx), None);
    assert_eq!(tab(&pane, cx), (4, "a.txt".to_owned(), false));

    // README.md keeps its Markdown buttons.
    activate(&pane, 1, cx);
    assert_eq!(
        strip(&pane, cx),
        [&["markdown-toggle", "markdown-side"][..], &STANDARD[..]].concat()
    );
}

#[gpui::test]
fn the_toggle_swaps_the_editor_for_its_table_and_back(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.csv", PEOPLE)], cx);
    settle(cx);
    let pane = pane(&workbench, cx);
    let editor = active_editor(&workbench, cx);
    // An edit, so the tab is dirty.
    cx.simulate_input("x");
    draw(cx);
    let before = text(&editor, cx);
    assert_eq!(tab(&pane, cx), (1, "a.csv".to_owned(), true));

    // The table shows in the tab, focused; the tab is still the file's.
    click_toggle(cx);
    let table = in_place(&pane, cx).expect("the table shows in the tab");
    let source = table.read_with(cx, |table, _| table.source().clone());
    assert_eq!(source, editor.downgrade());
    assert!(is_focused(&table, cx));
    assert_eq!(tab(&pane, cx), (1, "a.csv".to_owned(), true));
    assert_eq!(panes(&workbench, cx).len(), 1);
    assert_eq!(active_editor(&workbench, cx), editor);
    let rows = table.read_with(cx, |table, _| table.shown_rows());
    let names: Vec<_> = rows.iter().map(|(_, cells)| cells[0].as_str()).collect();
    assert_eq!(names, ["Alice", "Bob"]);
    assert!(cx.debug_bounds("csv-table-grid").is_some(), "drawn");
    assert_eq!(
        strip(&pane, cx),
        [&["csv-toggle"][..], &STANDARD[..]].concat()
    );
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Code));
    assert_eq!(button("csv-side", cx), None);
    assert_eq!(
        tooltip(&pane, "csv-toggle", cx).as_deref(),
        Some("Show Text")
    );
    assert_eq!(
        last_run(&workbench, cx),
        ("csv.toggle_table".to_owned(), Source::Mouse)
    );

    // Back: the same editor, focused, its text and dirty mark as they were.
    click_toggle(cx);
    assert_eq!(in_place(&pane, cx), None);
    assert_eq!(cx.debug_bounds("csv-table-grid"), None);
    assert!(is_focused(&editor, cx));
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Table));
    assert_eq!(text(&editor, cx), before);
    assert_eq!(tab(&pane, cx), (1, "a.csv".to_owned(), true));

    // The command, from the editor, then from the table.
    toggle_in(csv_editor(), cx);
    let table = in_place(&pane, cx).expect("toggled from the editor");
    assert!(is_focused(&table, cx));
    toggle_in(ContextFrame::new("editor"), cx);
    assert_eq!(in_place(&pane, cx), Some(table), "not a csv editor's frame");
    toggle_in(ContextFrame::new("csv_table"), cx);
    assert_eq!(in_place(&pane, cx), None);
    assert!(is_focused(&editor, cx));
    assert_eq!(text(&editor, cx), before);
    assert_eq!(tab(&pane, cx), (1, "a.csv".to_owned(), true));
}

#[gpui::test]
fn the_table_keeps_its_tab_and_saves(cx: &mut TestAppContext) {
    let files = [("a.txt", "a\n"), ("a.csv", PEOPLE)];
    let (dir, workbench, cx) = opened(&files, cx);
    settle(cx);
    let left = pane(&workbench, cx);
    let editor = active_editor(&workbench, cx);
    click_toggle(cx);
    let table = in_place(&left, cx).expect("shown");
    let shows = |pane: &Entity<Pane>, what: &str, cx: &mut VisualTestContext| {
        assert_eq!(in_place(pane, cx).as_ref(), Some(&table), "{what}");
        assert!(is_focused(&table, cx), "{what}: focused");
        assert_eq!(icon(pane, "csv-toggle", cx), Some(Icon::Code), "{what}");
    };

    // Another tab shown, and this one again.
    activate(&left, 0, cx);
    assert_eq!(in_place(&left, cx), None);
    activate(&left, 1, cx);
    shows(&left, "shown again", cx);

    // Moved to another pane.
    run_in("pane.move_tab_right", &[], cx);
    let [_, right] = <[_; 2]>::try_from(panes(&workbench, cx)).expect("split");
    assert_eq!(tab(&right, cx), (1, "a.csv".to_owned(), false));
    shows(&right, "moved to a split", cx);

    // Edited, then saved with the table shown.
    editor.update(cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.model_mut().insert("id,");
        cx.notify();
    });
    settle(cx);
    assert!(tab(&right, cx).2, "dirty");
    cx.simulate_keystrokes("cmd-s");
    draw(cx);
    let saved = fs::read_to_string(dir.path().join("a.csv")).unwrap();
    assert_eq!(saved, format!("id,{PEOPLE}"));
    assert!(!editor.read_with(cx, |editor, _| editor.model().is_dirty()));
    shows(&right, "after the save", cx);
}

#[gpui::test]
fn a_place_in_the_text_shows_the_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.csv", "a,b\n1,2\n3,4\n")], cx);
    settle(cx);
    let pane = pane(&workbench, cx);
    let editor = active_editor(&workbench, cx);
    click_toggle(cx);
    assert!(in_place(&pane, cx).is_some());

    let path = root(&workbench, cx).join("a.csv");
    open_at(&workbench, &path, 3, 2, cx);
    assert_eq!(in_place(&pane, cx), None);
    assert!(is_focused(&editor, cx));
    let start = "a,b\n1,2\n".len() + 1;
    assert_eq!(selected(&editor, cx), start..start);
}

#[gpui::test]
fn enter_on_a_cell_shows_its_field_in_the_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.csv", PEOPLE)], cx);
    settle(cx);
    let pane = pane(&workbench, cx);
    let editor = active_editor(&workbench, cx);
    // Read-only, so its cells aren't edited: Enter shows them in the text.
    editor.update(cx, |editor, cx| editor.set_read_only(true, cx));
    click_toggle(cx);
    let table = in_place(&pane, cx).expect("shown");
    let grid = table.read_with(cx, |table, _| table.table().clone());

    // Row 2's second cell: Bob's age.
    grid.update(cx, |grid, cx| grid.set_focused_cell(Some((1, 1)), cx));
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(in_place(&pane, cx), None);
    assert!(is_focused(&editor, cx));
    let ten = PEOPLE.find("10").unwrap();
    assert_eq!(selected(&editor, cx), ten..ten + 2);

    // The toggle back to the text selects the focused cell's field too.
    click_toggle(cx);
    let table = in_place(&pane, cx).expect("shown again");
    let grid = table.read_with(cx, |table, _| table.table().clone());
    grid.update(cx, |grid, cx| grid.set_focused_cell(Some((0, 0)), cx));
    draw(cx);
    click_toggle(cx);
    assert_eq!(in_place(&pane, cx), None);
    assert!(is_focused(&editor, cx));
    let alice = PEOPLE.find("Alice").unwrap();
    assert_eq!(selected(&editor, cx), alice..alice + "Alice".len());
}

/// Makes an editor of `name` holding `text` in the workbench's root as a
/// restore makes it, not as the pane does, so its language loads in the
/// background, and lands it in the pane before that's done: a restore's own
/// tasks under the test scheduler finish the load first. Then draws the
/// tab's first frame, before anything else runs. The table it showed, the
/// text not drawn then, and the editor.
fn first_frame(
    workbench: &Entity<Workbench>,
    name: &str,
    text: &str,
    cx: &mut VisualTestContext,
) -> (Option<Entity<CsvTableView>>, Entity<EditorView>) {
    let path = root(workbench, cx).join(name);
    fs::write(&path, text).unwrap();
    let pane = pane(workbench, cx);
    let editor = cx.update(|window, cx| {
        let model = EditorModel::open(&path).unwrap();
        let editor = cx.new(|cx| EditorView::new(model, EditorTheme::default_dark(cx), cx));
        pane.update(cx, |pane, cx| {
            pane.insert_item(Box::new(editor.clone()), None, window, cx)
        });
        window.draw(cx).clear(cx);
        editor
    });
    let drawn = editor.read_with(cx, |editor, _| editor.viewport_rows());
    let table = in_place(&pane, cx);
    assert_eq!(drawn.is_none(), table.is_some(), "the table, or the text");
    assert_eq!(active_editor(workbench, cx), editor);
    (table, editor)
}

/// Whether no file has loaded `language` yet. Each test is a process of
/// its own under nextest, where this holds at a test's start.
fn cold(language: &str) -> bool {
    std::env::var_os("NEXTEST").is_none() || fe_syntax::loaded_language(language).is_none()
}

/// Settings associating files matching `pattern` with `language`.
fn associating(pattern: &str, language: &str) -> fe_config::Settings {
    let mut settings = fe_config::Settings::default();
    (settings.files.associations).insert(pattern.to_owned(), language.to_owned());
    settings.files.user_entries = vec![[pattern.to_owned(), language.to_owned()]];
    settings
}

#[gpui::test]
fn a_restored_csv_tab_shows_its_table_from_its_first_frame(cx: &mut TestAppContext) {
    // Tables open as the setting has it by default.
    let (_dir, workbench, cx) =
        crate::workbench_commands::markdown_preview_buttons_tests::opened(&[], cx);
    assert!(cold("csv"));
    let (table, _) = first_frame(&workbench, "a.csv", PEOPLE, cx);
    let table = table.expect("the table shows in the first frame");
    settle(cx);
    assert_eq!(in_place(&pane(&workbench, cx), cx), Some(table.clone()));
    let rows = table.read_with(cx, |table, _| table.shown_rows());
    assert_eq!(rows.len(), 2);
}

#[gpui::test]
fn a_csv_file_associated_with_tsv_shows_its_table_from_its_first_frame(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) =
        crate::workbench_commands::markdown_preview_buttons_tests::opened(&[], cx);
    reload_settings(&workbench, associating("*.csv", "tsv"), cx);
    assert!(cold("tsv"));
    let (table, _) = first_frame(&workbench, "a.csv", "a\tb,c\n1\t2,3\n", cx);
    let table = table.expect("the table shows in the first frame");
    settle(cx);
    let names = table.read_with(cx, |table, _| table.column_names());
    assert_eq!(names, ["a", "b,c"], "split on tabs");
}

#[gpui::test]
fn a_tsv_file_associated_with_csv_shows_its_table_from_its_first_frame(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) =
        crate::workbench_commands::markdown_preview_buttons_tests::opened(&[], cx);
    reload_settings(&workbench, associating("*.tsv", "csv"), cx);
    assert!(cold("csv"));
    let (table, _) = first_frame(&workbench, "a.tsv", "a\tb,c\n1\t2,3\n", cx);
    let table = table.expect("the table shows in the first frame");
    settle(cx);
    let names = table.read_with(cx, |table, _| table.column_names());
    assert_eq!(names, ["a\tb", "c"], "split on commas");
}

#[gpui::test]
fn a_csv_file_associated_with_another_language_stays_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) =
        crate::workbench_commands::markdown_preview_buttons_tests::opened(&[], cx);
    reload_settings(&workbench, associating("*.csv", "json"), cx);
    let (table, editor) = first_frame(&workbench, "a.csv", "[1, 2]\n", cx);
    assert_eq!(table, None);
    settle(cx);
    assert_eq!(
        in_place(&pane(&workbench, cx), cx),
        None,
        "its own language loaded"
    );
    let language = editor.read_with(cx, |editor, _| editor.syntax().map(|s| s.language().name()));
    assert_eq!(language, Some("json"));
}

/// Opens `path` at `line` and `column`, from 1, as a go to does.
fn open_at(
    workbench: &Entity<Workbench>,
    path: &Path,
    line: u32,
    column: u32,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.open_document_at(path.to_owned(), Some(line), Some(column), window, cx)
        })
    })
    .detach();
    settle(cx);
}
