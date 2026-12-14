//! Copying a results view's rows and exporting a whole result (T2412), on
//! the Run SQL fixture (`sql_run`). The save panel is answered with
//! `simulate_new_path_selection`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{
    draw, run_command,
    sql_run::{Fixture, choose, dispatch, opened, select, settled},
};
use crate::{
    path_commands::RevealSeam, query_results_view::QueryResultsView,
    terminal_panel::terminal_tabs_tests::until,
};

/// Runs `sql` from the fixture's editor.
fn ran<'a>(
    sql: &str,
    cx: &'a mut TestAppContext,
) -> (Fixture, Entity<QueryResultsView>, &'a mut VisualTestContext) {
    let (f, cx) = opened(sql, false, cx);
    choose(&f, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    (f, view, cx)
}

/// `1..=last` as rows, then nothing more.
fn counting(last: u32) -> String {
    format!(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < {last})
         SELECT x FROM c;"
    )
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    (cx.read_from_clipboard())
        .and_then(|item| item.text())
        .unwrap_or_default()
}

fn export_text(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, _| {
        view.export_text().unwrap_or_default().to_string()
    })
}

/// Runs `results.export` and answers its save panel with `name` in the
/// fixture's folder: the file chosen, and the name suggested.
fn export_to(f: &Fixture, name: &str, cx: &mut VisualTestContext) -> (PathBuf, PathBuf) {
    run_command("results.export", cx);
    assert!(cx.did_prompt_for_new_path(), "the save panel shows");
    let target = f.root.join(name);
    let mut folder = PathBuf::new();
    let chosen = target.clone();
    cx.simulate_new_path_selection(|dir| {
        folder = dir.to_owned();
        Some(chosen)
    });
    cx.run_until_parked();
    (target, folder)
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[gpui::test]
fn export_writes_every_row_not_just_loaded(cx: &mut TestAppContext) {
    let (f, view, cx) = ran(&counting(1234), cx);
    assert_eq!(
        view.read_with(cx, |view, cx| view.shown_rows(cx).len()),
        500
    );
    let (target, folder) = export_to(&f, "out.csv", cx);
    assert_eq!(folder, f.root);
    until(cx, "the export", |cx| {
        export_text(&view, cx).starts_with("Exported")
    });
    assert_eq!(export_text(&view, cx), "Exported 1,234 rows to out.csv");
    let csv = fs::read_to_string(&target).unwrap();
    assert_eq!(csv.lines().count(), 1_235);
    assert!(csv.starts_with("x\r\n1\r\n") && csv.ends_with("\r\n1234\r\n"));
    assert!(!files(&f.root).iter().any(|name| name.ends_with(".tmp")));
    // The grid's own paging was left alone.
    let state = view.read_with(cx, |view, _| view.state_text().to_string());
    assert_eq!(state, "500 rows · more");

    // Reveal shows the file written.
    static REVEALED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    cx.update(|_, cx| {
        cx.set_global(RevealSeam(|path, _| {
            *REVEALED.lock().unwrap() = Some(path.to_owned());
        }))
    });
    draw(cx);
    let reveal = cx.debug_bounds("sql-results-export-button").unwrap();
    cx.simulate_click(reveal.center(), gpui::Modifiers::default());
    assert_eq!(*REVEALED.lock().unwrap(), Some(target));
}

#[gpui::test]
fn copy_rows_as_tsv_and_csv_copies_the_loaded_rows_as_sorted(cx: &mut TestAppContext) {
    let (_f, view, cx) = ran(
        "SELECT 'b,1' AS name, NULL AS note UNION ALL SELECT 'a', 'x' || char(9) || 'y';",
        cx,
    );
    run_command("results.copy_rows_tsv", cx);
    assert_eq!(clipboard(cx), "name\tnote\nb,1\t\na\tx y");
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    run_command("results.copy_rows_csv", cx);
    assert_eq!(clipboard(cx), "name,note\r\na,x\ty\r\n\"b,1\",\r\n");
}

#[gpui::test]
fn copy_rows_as_json(cx: &mut TestAppContext) {
    let (_f, view, cx) = ran(
        "SELECT 'b' AS name, 2 AS n, NULL AS n UNION ALL SELECT 'a', 1.5, x'0a';",
        cx,
    );
    run_command("results.copy_rows_json", cx);
    assert_eq!(
        clipboard(cx),
        r#"[{"name":"b","n":2,"n_2":null},{"name":"a","n":1.5,"n_2":"0a"}]"#
    );
    // As sorted.
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    run_command("results.copy_rows_json", cx);
    assert!(
        clipboard(cx).starts_with(r#"[{"name":"a","#),
        "{}",
        clipboard(cx)
    );
}

#[gpui::test]
fn export_to_a_json_name_writes_json(cx: &mut TestAppContext) {
    let (f, view, cx) = ran(&counting(1234), cx);
    let (target, _) = export_to(&f, "out.JSON", cx);
    until(cx, "the export", |cx| {
        export_text(&view, cx).starts_with("Exported")
    });
    let rows: Vec<String> = (1..=1234).map(|x| format!(r#"{{"x":{x}}}"#)).collect();
    assert_eq!(
        fs::read_to_string(target).unwrap(),
        format!("[{}]", rows.join(","))
    );
}

#[gpui::test]
fn exporting_a_write_is_refused(cx: &mut TestAppContext) {
    let (f, view, cx) = ran("INSERT INTO users (name) VALUES ('di') RETURNING *;", cx);
    run_command("results.export", cx);
    assert!(!cx.did_prompt_for_new_path());
    assert_eq!(export_text(&view, cx), "Only queries can be exported");
    assert_eq!(
        files(&f.root)
            .iter()
            .filter(|n| n.ends_with(".csv"))
            .count(),
        0
    );
}

#[gpui::test]
fn exporting_in_a_transaction_is_refused(cx: &mut TestAppContext) {
    let (f, cx) = opened("BEGIN; SELECT name FROM users;", false, cx);
    choose(&f, cx);
    // Both statements.
    select(&f.editor, 0..30, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    run_command("results.export", cx);
    assert!(!cx.did_prompt_for_new_path());
    assert_eq!(
        export_text(&view, cx),
        "Commit or roll back before exporting"
    );
}

/// The export's line for `sql`'s result, all its statements run.
fn export_refusal(sql: &str, cx: &mut TestAppContext) -> String {
    let (f, cx) = opened(sql, false, cx);
    choose(&f, cx);
    select(&f.editor, 0..sql.len(), cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    run_command("results.export", cx);
    assert!(!cx.did_prompt_for_new_path());
    export_text(&view, cx)
}

const SESSION: &str = "Can't export: the result depends on this session's temporary tables, attached databases, \
     settings or counters";

#[gpui::test]
fn exporting_past_a_temp_table_is_refused(cx: &mut TestAppContext) {
    let sql = "CREATE TEMP TABLE users (name); SELECT * FROM users;";
    assert_eq!(export_refusal(sql, cx), SESSION);
}

#[gpui::test]
fn exporting_with_a_database_attached_is_refused(cx: &mut TestAppContext) {
    let sql = "ATTACH ':memory:' AS aux; SELECT * FROM users;";
    assert_eq!(export_refusal(sql, cx), SESSION);
}

#[gpui::test]
fn exporting_a_pragma_read_is_refused(cx: &mut TestAppContext) {
    let sql = "PRAGMA foreign_keys = ON; SELECT * FROM pragma_foreign_keys;";
    assert_eq!(export_refusal(sql, cx), SESSION);
}

#[gpui::test]
fn exporting_a_direct_pragma_is_refused(cx: &mut TestAppContext) {
    assert_eq!(export_refusal("PRAGMA foreign_keys;", cx), SESSION);
}

#[gpui::test]
fn exporting_a_connection_counter_is_refused(cx: &mut TestAppContext) {
    let sql = "INSERT INTO users (name) VALUES ('di');
               SELECT last_insert_rowid(), changes(), total_changes();";
    assert_eq!(export_refusal(sql, cx), SESSION);
}

#[gpui::test]
fn cancel_stops_an_export_and_leaves_no_file(cx: &mut TestAppContext) {
    // 1,200 rows, then a step that never finds another: an export that has
    // written two pages waits in the engine until it's interrupted.
    let (f, view, cx) = ran(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c)
         SELECT x FROM c WHERE x <= 1200;",
        cx,
    );
    let before = files(&f.root);
    export_to(&f, "out.csv", cx);
    until(cx, "two pages", |cx| {
        export_text(&view, cx) == "Exporting… 1,000 rows"
    });
    assert!(files(&f.root).iter().any(|name| name.ends_with(".tmp")));
    draw(cx);
    let cancel = cx.debug_bounds("sql-results-export-button").unwrap();
    cx.simulate_click(cancel.center(), gpui::Modifiers::default());
    until(cx, "the file goes", |_| files(&f.root) == before);
    assert_eq!(export_text(&view, cx), "");
}

#[gpui::test]
fn the_menu_button_closes_its_menu(cx: &mut TestAppContext) {
    let (_f, _view, cx) = ran("SELECT 1 AS a;", cx);
    draw(cx);
    let more = cx.debug_bounds("sql-results-more").unwrap();
    // A corner, which a menu opened at the pointer wouldn't cover.
    let at = more.origin + gpui::point(gpui::px(1.), gpui::px(1.));
    cx.simulate_click(at, gpui::Modifiers::default());
    draw(cx);
    cx.simulate_click(at, gpui::Modifiers::default());
    draw(cx);
    // No menu to take the keys.
    cx.simulate_keystrokes("down enter");
    assert_eq!(clipboard(cx), "");
    cx.simulate_click(at, gpui::Modifiers::default());
    draw(cx);
    cx.simulate_keystrokes("down enter");
    assert_eq!(clipboard(cx), "a\n1");
}

#[gpui::test]
fn the_header_menu_copies_and_exports(cx: &mut TestAppContext) {
    let (_f, _view, cx) = ran("SELECT 1 AS a;", cx);
    draw(cx);
    let more = cx.debug_bounds("sql-results-more").unwrap();
    cx.simulate_click(more.center(), gpui::Modifiers::default());
    draw(cx);
    cx.simulate_keystrokes("down enter");
    assert_eq!(clipboard(cx), "a\n1");
}
