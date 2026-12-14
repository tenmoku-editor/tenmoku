//! Query History (T2413): each statement run is kept, newest first, and the
//! picker puts one back at the caret (Enter) or runs it too (alt-enter).

use std::{path::PathBuf, time::Duration};

use fe_db::Dialect;
use fe_ui::DataTableEvent;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{
    draw, run_command,
    sql_run::{Fixture, choose, dispatch, opened, results, select, settled, state},
};
use crate::{
    databases_store,
    picker::Picker,
    query_results_view::Source,
    sql_history::{self, Entry, HistoryPicker},
    terminal_panel::terminal_tabs_tests::until,
};

/// A [`Fixture`] on `text`, its connection chosen and its history kept.
fn history<'a>(text: &str, cx: &'a mut TestAppContext) -> (Fixture, &'a mut VisualTestContext) {
    let (f, cx) = opened(text, false, cx);
    let dir = f.state.path().to_owned();
    cx.update(|_, cx| sql_history::set_state_dir(cx, dir));
    choose(&f, cx);
    (f, cx)
}

fn file(f: &Fixture) -> PathBuf {
    f.state.path().join("databases/history.jsonl")
}

/// The history's entries, newest first, once those queued are written.
fn entries(cx: &mut VisualTestContext) -> Vec<sql_history::Entry> {
    let mut loaded = cx.update(|_, cx| sql_history::load(cx));
    cx.run_until_parked();
    cx.foreground_executor().block_test(&mut loaded)
}

/// Runs the statement the caret at `at` is in, and waits for it.
fn run_at(f: &Fixture, at: usize, cx: &mut VisualTestContext) {
    select(&f.editor, at..at, cx);
    dispatch("sql.run", cx);
    settled(&f.editor, cx);
}

fn picker(f: &Fixture, cx: &mut VisualTestContext) -> Entity<Picker<HistoryPicker>> {
    run_command("sql.history", cx);
    let picker = (f.workbench)
        .read_with(cx, |workbench, cx| workbench.history_picker(cx))
        .expect("the picker shows");
    until(cx, "the history", |cx| {
        picker.read_with(cx, |picker, _| picker.delegate.loaded())
    });
    draw(cx);
    picker
}

fn text(f: &Fixture, cx: &mut VisualTestContext) -> String {
    (f.editor).read_with(cx, |editor, _| editor.model().text().to_string())
}

#[gpui::test]
fn runs_are_recorded_newest_first(cx: &mut TestAppContext) {
    let sql = "SELECT name FROM users;\n\
        UPDATE users SET name = 'al' WHERE id = 1;\n\
        SELECT * FROM nope;";
    let (f, cx) = history(sql, cx);
    for at in [0, 30, sql.len() - 3] {
        run_at(&f, at, cx);
    }
    let picker = picker(&f, cx);
    let shown = picker.read_with(cx, |picker, _| picker.delegate.shown());
    let row = |a: &str, b: &str| (a.to_owned(), "shop".to_owned(), b.to_owned());
    assert_eq!(
        shown,
        [
            row("SELECT * FROM nope;", "failed"),
            row(
                "UPDATE users SET name = 'al' WHERE id = 1;",
                "1 row changed"
            ),
            row("SELECT name FROM users;", "3 rows"),
        ]
    );
    let entries = entries(cx);
    assert_eq!(entries[0].error.as_deref(), Some("no such table: nope"));
    assert!(!entries[0].ok && entries[2].ok);
    assert_eq!(entries[2].connection.id, f.id);
    assert!(entries[2].at.ends_with('Z'), "{}", entries[2].at);

    // The query matches the statement and the connection's name.
    cx.simulate_input("upd");
    draw(cx);
    assert_eq!(
        picker.read_with(cx, |picker, _| picker.delegate.shown().len()),
        1
    );
}

#[gpui::test]
fn enter_inserts_at_the_caret(cx: &mut TestAppContext) {
    let (f, cx) = history("SELECT 1 AS a;\n", cx);
    run_at(&f, 0, cx);
    let end = text(&f, cx).len();
    select(&f.editor, end..end, cx);
    picker(&f, cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(text(&f, cx), "SELECT 1 AS a;\nSELECT 1 AS a;\n");
    let caret = (f.editor).read_with(cx, |editor, _| editor.model().primary_selection().head());
    assert_eq!(caret, text(&f, cx).len());
    assert_eq!(entries(cx).len(), 1, "nothing ran");

    // With no SQL editor active, a new untitled one, bound to the entry's
    // connection.
    let a = f.root.join("a.rs");
    let pane = f
        .workbench
        .read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(a.clone(), window, cx)));
    until(cx, "a.rs", |cx| {
        f.workbench.read_with(cx, |workbench, cx| {
            let editor = workbench.active_editor(cx);
            editor.is_some_and(|editor| editor.read(cx).model().path() == Some(a.as_path()))
        })
    });
    picker(&f, cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    let editor = (f.workbench)
        .read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned())
        .unwrap();
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.model().path(), None);
        assert_eq!(editor.model().text().to_string(), "SELECT 1 AS a;\n");
    });
    let status = f.workbench.read_with(cx, |workbench, _| {
        workbench.sql_status().map(|status| status.to_string())
    });
    assert_eq!(status.as_deref(), Some("shop"));
}

#[gpui::test]
fn alt_enter_inserts_and_runs(cx: &mut TestAppContext) {
    let (f, cx) = history("SELECT name FROM users;\n", cx);
    run_at(&f, 0, cx);
    // An unfinished statement before the caret isn't run with it.
    editor_text(&f, "DELETE FROM users\n", cx);
    picker(&f, cx);
    cx.simulate_keystrokes("alt-enter");
    draw(cx);
    assert!(
        f.workbench
            .read_with(cx, |workbench, cx| workbench.history_picker(cx))
            .is_none(),
        "dismissed"
    );
    assert_eq!(text(&f, cx), "DELETE FROM users\nSELECT name FROM users;\n");
    let view = settled(&f.editor, cx);
    assert!(
        state(&view, cx).starts_with("3 rows"),
        "{}",
        state(&view, cx)
    );
    let entries = entries(cx);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].sql, "SELECT name FROM users;");
}

/// Replaces the editor's text with `new`, the caret at its end.
fn editor_text(f: &Fixture, new: &str, cx: &mut VisualTestContext) {
    let all = 0..text(f, cx).len();
    let new = new.to_owned();
    f.editor.update(cx, |editor, cx| {
        let end = new.len();
        editor.edit_and_reveal(|_| vec![(all, new)], cx);
        editor.select_and_reveal(end..end, cx);
    });
    draw(cx);
}

#[gpui::test]
fn history_is_capped(cx: &mut TestAppContext) {
    let (f, cx) = history("", cx);
    let store = cx.update(|_, cx| databases_store::store(cx));
    let connection = store.read_with(cx, |store, _| store.connection(&f.id).cloned().unwrap());
    cx.update(|_, cx| {
        sql_history::set_caps(cx, 10, 8);
        for n in 1..=1005 {
            let mut entry = Entry::new(&format!("DELETE {n};"), &connection, Duration::ZERO);
            entry.changed = Some(n);
            sql_history::record(entry, cx);
        }
    });
    let kept: Vec<u64> = (entries(cx).iter())
        .map(|entry| entry.changed.unwrap())
        .collect();
    assert!((8..10).contains(&kept.len()), "{kept:?}");
    let newest: Vec<u64> = (0..kept.len() as u64).map(|n| 1005 - n).collect();
    assert_eq!(kept, newest);

    // A malformed line, even one cut short, is skipped.
    let mut written = std::fs::read_to_string(file(&f)).unwrap();
    written.push_str("{\"sql\":");
    std::fs::write(file(&f), written).unwrap();
    assert_eq!(entries(cx).len(), kept.len());
    cx.update(|_, cx| {
        sql_history::set_caps(cx, 100, 80);
        let long = "é".repeat(sql_history::SQL_CAP);
        sql_history::record(Entry::new(&long, &connection, Duration::ZERO), cx);
    });
    let after = entries(cx);
    assert_eq!(after.len(), kept.len() + 1);
    assert_eq!(after[0].sql.len(), sql_history::SQL_CAP);
}

#[gpui::test]
fn refused_runs_are_not_recorded(cx: &mut TestAppContext) {
    let (f, cx) = history("DELETE FROM users;", cx);
    let store = cx.update(|_, cx| databases_store::store(cx));
    store.update(cx, |store, cx| store.set_read_only(&f.id, true, cx));
    run_at(&f, 0, cx);
    assert!(entries(cx).is_empty());

    // Nor one declined on production.
    store.update(cx, |store, cx| {
        store.set_read_only(&f.id, false, cx);
        store.set_production(&f.id, true, cx);
    });
    dispatch("sql.run", cx);
    cx.simulate_prompt_answer("Cancel");
    draw(cx);
    assert!(entries(cx).is_empty());
}

#[gpui::test]
fn clear_asks_then_empties(cx: &mut TestAppContext) {
    let (f, cx) = history("SELECT 1;", cx);
    run_at(&f, 0, cx);
    run_command("sql.clear_history", cx);
    cx.simulate_prompt_answer("Cancel");
    draw(cx);
    assert_eq!(entries(cx).len(), 1);
    run_command("sql.clear_history", cx);
    cx.simulate_prompt_answer("Clear");
    draw(cx);
    assert!(entries(cx).is_empty());
    assert_eq!(std::fs::read_to_string(file(&f)).unwrap(), "");
}

/// Asks the editor's results grid for its next page.
fn next_page(f: &Fixture, cx: &mut VisualTestContext) {
    let view = results(&Source::Editor(f.editor.entity_id()), cx);
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |_, cx| cx.emit(DataTableEvent::NearEnd));
}

/// A query of `rows` numbers, failing at the one after `fails`.
fn numbers(rows: u32, fails: u32) -> String {
    format!(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {rows}) \
         SELECT CASE WHEN x > {fails} THEN abs(-9223372036854775808) ELSE x END FROM c;"
    )
}

#[gpui::test]
fn a_later_page_amends_its_entry(cx: &mut TestAppContext) {
    let (f, cx) = history(&numbers(700, 700), cx);
    run_at(&f, 0, cx);
    let first = entries(cx);
    assert_eq!((first[0].rows, first[0].more), (Some(500), true));
    next_page(&f, cx);
    until(cx, "the last page", |cx| entries(cx)[0].rows == Some(700));
    let after = entries(cx);
    assert_eq!(after.len(), 1);
    assert!(!after[0].more && after[0].at == first[0].at);

    // One that fails on a later page is a failure.
    editor_text(&f, &numbers(2000, 700), cx);
    dispatch("sql.run", cx);
    settled(&f.editor, cx);
    assert!(entries(cx)[0].ok);
    next_page(&f, cx);
    until(cx, "the error", |cx| !entries(cx)[0].ok);
    let after = entries(cx);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0].error.as_deref(), Some("integer overflow"));
}

#[gpui::test]
fn ending_a_held_statement_fails_a_write_and_not_a_query(cx: &mut TestAppContext) {
    let insert = "INSERT INTO users (name) \
        WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 700) \
        SELECT 'n' || x FROM c RETURNING id;";
    let (f, cx) = history(insert, cx);
    run_at(&f, 0, cx);
    assert!(entries(cx)[0].ok, "held");
    // The next run ends it, rolling it back.
    editor_text(&f, &numbers(700, 700), cx);
    dispatch("sql.run", cx);
    until(cx, "rolled back", |cx| {
        let entries = entries(cx);
        entries.len() == 2 && !entries[1].ok
    });
    settled(&f.editor, cx);
    // Ending a query holding rows leaves it as it was.
    editor_text(&f, "SELECT count(*) FROM users;", cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    until(cx, "three rows", |cx| state(&view, cx).starts_with("1 row"));
    let entries = entries(cx);
    assert_eq!(entries.len(), 3);
    assert_eq!((entries[1].ok, entries[1].rows), (true, Some(500)));
}

#[gpui::test]
fn a_run_no_view_reads_is_recorded(cx: &mut TestAppContext) {
    let (f, cx) = history("", cx);
    let store = cx.update(|_, cx| databases_store::store(cx));
    let connection = store.read_with(cx, |store, _| store.connection(&f.id).cloned().unwrap());
    let database = store.update(cx, |store, cx| store.database(&f.id, cx));
    cx.run_until_parked();
    let database = cx
        .foreground_executor()
        .block_test(database)
        .unwrap()
        .unwrap();
    let sql = "DELETE FROM users;\nSELECT 1;".to_owned();
    let run = database.run(sql.clone(), Dialect::Sqlite);
    let events = run.events.clone();
    cx.update(|_, cx| drop(sql_history::follow(events, sql, &connection, cx)));
    until(cx, "both", |cx| entries(cx).len() == 2);
    assert_eq!(entries(cx)[1].changed, Some(3));
    drop(run);
}

#[gpui::test]
fn a_statement_is_matched_to_its_end(cx: &mut TestAppContext) {
    let sql = format!("SELECT {}\nFROM zebra;", "1, ".repeat(400));
    let (f, cx) = history("", cx);
    let store = cx.update(|_, cx| databases_store::store(cx));
    let connection = store.read_with(cx, |store, _| store.connection(&f.id).cloned().unwrap());
    cx.update(|_, cx| sql_history::record(Entry::new(&sql, &connection, Duration::ZERO), cx));
    let picker = picker(&f, cx);
    cx.simulate_input("zebra");
    draw(cx);
    assert_eq!(
        picker.read_with(cx, |picker, _| picker.delegate.shown().len()),
        1
    );
}

#[gpui::test]
fn a_removed_connections_statement_asks_for_another(cx: &mut TestAppContext) {
    let (f, cx) = history("SELECT 1;", cx);
    run_at(&f, 0, cx);
    let store = cx.update(|_, cx| databases_store::store(cx));
    store.update(cx, |store, cx| store.remove(&f.id, cx));
    let a = f.root.join("a.rs");
    let pane = f
        .workbench
        .read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(a.clone(), window, cx)));
    until(cx, "a.rs", |cx| {
        f.workbench.read_with(cx, |workbench, cx| {
            let editor = workbench.active_editor(cx);
            editor.is_some_and(|editor| editor.read(cx).model().path() == Some(a.as_path()))
        })
    });
    picker(&f, cx);
    cx.simulate_keystrokes("alt-enter");
    draw(cx);
    let asked = (f.workbench).read_with(cx, |workbench, cx| workbench.connection_picker(cx));
    assert!(asked.is_some(), "asks for a connection");
}
