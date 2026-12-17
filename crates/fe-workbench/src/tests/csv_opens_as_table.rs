//! A csv or tsv file opens as its table (`editor.open_csv_as_table`), in its
//! tab's place as `csv.toggle_table` shows it, unless the open goes to a
//! place in the text, the file is too large for a table or the setting is
//! off.

use fe_config::SettingsEvent;
use fe_ui::Icon;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::reassigned_underline::settle;
use crate::{
    Pane, Workbench,
    csv_table::MAX_BYTES,
    csv_table_view::CsvTableView,
    pane::Reveal,
    workbench_commands::markdown_preview_buttons_tests::{
        activate, active_editor, icon, is_focused, opened, pane,
    },
};

/// A header and two records.
const PEOPLE: &str = "name,age\nAlice,30\nBob,10\n";

/// The table shown in the place of `pane`'s active tab's editor.
fn table(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> Option<Entity<CsvTableView>> {
    pane.read_with(cx, |pane, _| {
        pane.tabs()[pane.active().unwrap()].table().cloned()
    })
}

/// Opens `name` in the workbench's root in the active pane, at `reveal`.
fn open(
    workbench: &Entity<Workbench>,
    name: &str,
    reveal: Option<Reveal>,
    cx: &mut VisualTestContext,
) {
    let pane = pane(workbench, cx);
    let path = workbench.read_with(cx, |workbench, _| workbench.root().unwrap().join(name));
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open_at(path, reveal, window, cx)));
    settle(cx);
}

/// Writes `text` as `name` in the workbench's root.
fn write(workbench: &Entity<Workbench>, name: &str, text: &str, cx: &mut VisualTestContext) {
    let path = workbench.read_with(cx, |workbench, _| workbench.root().unwrap().join(name));
    std::fs::write(path, text).unwrap();
}

/// Reloads the settings with `editor.open_csv_as_table` as `on`, for the
/// csv tests that start from the text too.
pub(crate) fn set_open_as_table(
    workbench: &Entity<Workbench>,
    on: bool,
    cx: &mut VisualTestContext,
) {
    let mut settings = fe_config::Settings::default();
    settings.editor.open_csv_as_table = on;
    let event = SettingsEvent {
        settings: std::sync::Arc::new(settings),
        previous: Default::default(),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    settle(cx);
}

/// Asserts that the active tab shows its table, focused.
fn shows_table(workbench: &Entity<Workbench>, what: &str, cx: &mut VisualTestContext) {
    let pane = pane(workbench, cx);
    let table = table(&pane, cx).unwrap_or_else(|| panic!("{what}: the table shows"));
    assert!(is_focused(&table, cx), "{what}: focused");
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Code), "{what}");
}

/// Asserts that the active tab shows its text, focused.
fn shows_text(workbench: &Entity<Workbench>, what: &str, cx: &mut VisualTestContext) {
    let pane = pane(workbench, cx);
    assert_eq!(table(&pane, cx), None, "{what}");
    let editor = active_editor(workbench, cx);
    assert!(is_focused(&editor, cx), "{what}: focused");
}

#[gpui::test]
fn a_csv_file_opens_as_its_table(cx: &mut TestAppContext) {
    let files = [
        ("a.txt", "a\n"),
        ("README.md", "# Readme\n"),
        ("b.tsv", "x\ty\n1\t2\n"),
        ("a.csv", PEOPLE),
    ];
    let (_dir, workbench, cx) = opened(&files, cx);
    settle(cx);
    let pane = pane(&workbench, cx);

    shows_table(&workbench, "a.csv", cx);
    let shown = table(&pane, cx).unwrap();
    let rows = shown.read_with(cx, |table, _| table.shown_rows());
    assert_eq!(rows.len(), 2);
    activate(&pane, 2, cx);
    shows_table(&workbench, "b.tsv", cx);
    for (ix, name) in [(0, "a.txt"), (1, "README.md")] {
        activate(&pane, ix, cx);
        shows_text(&workbench, name, cx);
    }
}

#[gpui::test]
fn the_setting_off_opens_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.txt", "a\n")], cx);
    set_open_as_table(&workbench, false, cx);
    write(&workbench, "a.csv", PEOPLE, cx);
    write(&workbench, "b.csv", PEOPLE, cx);
    open(&workbench, "a.csv", None, cx);
    shows_text(&workbench, "off", cx);

    // The open tab keeps its text; the next file opens as a table.
    set_open_as_table(&workbench, true, cx);
    shows_text(&workbench, "turned on", cx);
    open(&workbench, "b.csv", None, cx);
    shows_table(&workbench, "the next file", cx);
}

#[gpui::test]
fn an_open_at_a_place_opens_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.txt", "a\n")], cx);
    write(&workbench, "a.csv", PEOPLE, cx);
    let bob = PEOPLE.find("Bob").unwrap();
    open(&workbench, "a.csv", Some(Reveal::bytes(bob..bob)), cx);

    shows_text(&workbench, "a place", cx);
    let editor = active_editor(&workbench, cx);
    let head = editor.read_with(cx, |editor, _| editor.model().primary_selection().head());
    assert_eq!(head, bob);
}

#[gpui::test]
fn a_file_over_ten_megabytes_opens_as_text(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.txt", "a\n")], cx);
    let row = format!("{}\n", "x,".repeat(512));
    let text = row.repeat(MAX_BYTES / row.len() + 1);
    assert!(text.len() > MAX_BYTES);
    write(&workbench, "big.csv", &text, cx);
    open(&workbench, "big.csv", None, cx);

    shows_text(&workbench, "over the cap", cx);
}

#[gpui::test]
fn a_restored_csv_tab_opens_as_its_table(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(&[("a.txt", "a\n")], cx);
    write(&workbench, "a.csv", PEOPLE, cx);
    let path = workbench.read_with(cx, |workbench, _| workbench.root().unwrap().join("a.csv"));
    let entry = serde_json::json!({
        "panes": {
            "tree": { "pane": { "items": [{
                "kind": "fastedit.editor",
                "document": 0,
                "state": { "path": path.to_str().unwrap(), "caret": 9 },
            }], "active": 0 } },
            "active": [],
        },
    });
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.restore_layout(&entry, window, cx)
        })
    });
    settle(cx);

    let pane = pane(&workbench, cx);
    assert!(table(&pane, cx).is_some(), "the table shows");
    assert_eq!(icon(&pane, "csv-toggle", cx), Some(Icon::Code));
}
