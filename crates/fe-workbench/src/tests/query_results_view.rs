//! The results view (T2410): paging as the grid scrolls, sorting the loaded
//! rows, how values are drawn, the row cap and the transaction badge. Runs
//! go through `sql.run` in [`super::sql_run`]'s fixture.

use fe_ui::{CellStyle, TableModel as _};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{
    databases_panel::sql,
    sql_run::{Fixture, choose, dispatch, opened, select, settled, state},
};
use crate::{query_results_view::QueryResultsView, terminal_panel::terminal_tabs_tests::until};

/// Table `big` of `x` from 1 to 1,234.
const BIG: &str = "CREATE TABLE big AS
    WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c LIMIT 1234)
    SELECT x FROM c;";

/// `text` in `q.sql`, with [`BIG`] in the database, run at its start.
fn ran<'a>(text: &str, cx: &'a mut TestAppContext) -> (Fixture, &'a mut VisualTestContext) {
    let (f, cx) = opened(text, false, cx);
    sql(&f.root.join("shop.db"), BIG);
    choose(&f, cx);
    dispatch("sql.run", cx);
    (f, cx)
}

fn loaded(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> usize {
    view.read_with(cx, |view, cx| view.table().read(cx).model().row_count())
}

/// Scrolls the grid to its last row loaded, and draws.
fn scroll_to_end(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) {
    let table = view.read_with(cx, |view, _| view.table().clone());
    table.update(cx, |table, cx| {
        table.scroll_to(table.model().row_count().saturating_sub(1));
        cx.notify();
    });
    super::draw(cx);
}

/// The first column of the shown rows.
fn firsts(view: &Entity<QueryResultsView>, cx: &mut VisualTestContext) -> Vec<String> {
    let rows = view.read_with(cx, |view, cx| view.shown_rows(cx));
    rows.into_iter().map(|row| row[0].clone()).collect()
}

#[gpui::test]
fn rows_page_in_as_the_grid_scrolls(cx: &mut TestAppContext) {
    let (f, cx) = ran("SELECT x FROM big;", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "500 rows · more");
    assert_eq!(loaded(&view, cx), 500);
    until(cx, "every row", |cx| {
        scroll_to_end(&view, cx);
        loaded(&view, cx) == 1234
    });
    let now = state(&view, cx);
    assert!(now.starts_with("1,234 rows · "), "{now}");
    assert_eq!(firsts(&view, cx).last().map(String::as_str), Some("1234"));
}

#[gpui::test]
fn sorting_loaded_rows_says_so_while_more_remain(cx: &mut TestAppContext) {
    let text = "SELECT x FROM big;\nSELECT column1 FROM (VALUES (NULL), ('b'), (2), (1.5), ('a'));";
    let (f, cx) = ran(text, cx);
    let view = settled(&f.editor, cx);
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(state(&view, cx), "500 rows · more · sorted the loaded rows");
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(firsts(&view, cx)[..2], ["500", "499"]);
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(state(&view, cx), "500 rows · more");
    assert_eq!(firsts(&view, cx)[..2], ["1", "2"]);

    // Numbers before text, NULLs last, either way; nothing remains, so
    // nothing more is said.
    select(&f.editor, 20..20, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(firsts(&view, cx), ["1.5", "2", "a", "b", "NULL"]);
    assert!(
        state(&view, cx).starts_with("5 rows · "),
        "{}",
        state(&view, cx)
    );
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(firsts(&view, cx), ["b", "a", "2", "1.5", "NULL"]);
}

#[gpui::test]
fn nulls_blobs_and_numbers_are_drawn_as_such(cx: &mut TestAppContext) {
    let text = "SELECT NULL, 42, 1.5, 'text', zeroblob(1234), x'0102', hex(zeroblob(2500));";
    let (f, cx) = ran(text, cx);
    let view = settled(&f.editor, cx);
    let cells = view.read_with(cx, |view, cx| {
        let model = view.table().read(cx).model();
        (0..model.column_count())
            .map(|column| model.cell(0, column))
            .collect::<Vec<_>>()
    });
    let shown: Vec<(&str, CellStyle)> = (cells.iter().take(6))
        .map(|cell| (cell.text.as_ref(), cell.style))
        .collect();
    assert_eq!(
        shown,
        [
            ("NULL", CellStyle::Muted),
            ("42", CellStyle::Number),
            ("1.5", CellStyle::Number),
            ("text", CellStyle::Normal),
            ("<blob 1.2 KB>", CellStyle::Muted),
            ("<blob 2 B>", CellStyle::Muted),
        ]
    );
    // 5,000 characters of text, cut at 4 KiB.
    let long = &cells[6].text;
    assert_eq!(long.len(), 4096 + "…".len());
    assert!(long.ends_with('…'));
}

#[gpui::test]
fn the_row_cap_stops_fetching(cx: &mut TestAppContext) {
    let (f, cx) = ran("SELECT x FROM big;", cx);
    let view = settled(&f.editor, cx);
    view.update(cx, |view, _| view.set_row_cap(1000));
    until(cx, "the cap", |cx| {
        scroll_to_end(&view, cx);
        view.read_with(cx, |view, _| view.note()).is_some()
    });
    assert_eq!(
        view.read_with(cx, |view, _| view.note()).unwrap(),
        "Showing the first 1,000 rows. Export to get them all."
    );
    assert_eq!(loaded(&view, cx), 1000);
    // No more come.
    scroll_to_end(&view, cx);
    std::thread::sleep(std::time::Duration::from_millis(50));
    super::draw(cx);
    assert_eq!(loaded(&view, cx), 1000);
    let now = state(&view, cx);
    assert!(now.starts_with("1,000 rows · "), "{now}");
}

#[gpui::test]
fn transactions_show_a_badge(cx: &mut TestAppContext) {
    let text = "BEGIN;\nINSERT INTO users (name) VALUES ('di');\nCOMMIT;";
    let (f, cx) = ran(text, cx);
    let view = settled(&f.editor, cx);
    assert!(
        view.read_with(cx, |view, _| view.in_transaction()),
        "in one"
    );
    select(&f.editor, 8..8, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "1 row changed");
    assert!(view.read_with(cx, |view, _| view.in_transaction()), "still");
    select(&f.editor, text.len() - 2..text.len() - 2, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert!(
        !view.read_with(cx, |view, _| view.in_transaction()),
        "committed"
    );
}

#[gpui::test]
fn cancel_stops_a_slow_page(cx: &mut TestAppContext) {
    // The first page comes at once, as does the row after it that says
    // there's more; the second page never ends.
    let text = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) \
        SELECT x FROM c WHERE x <= 501 OR x > 1000000000000;";
    let (f, cx) = ran(text, cx);
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "500 rows · more");
    scroll_to_end(&view, cx);
    assert!(
        view.read_with(cx, |view, _| view.is_running()),
        "fetching runs"
    );
    assert!(
        state(&view, cx).starts_with("Running…"),
        "{}",
        state(&view, cx)
    );
    let cancelled = std::time::Instant::now();
    dispatch("sql.cancel", cx);
    until(cx, "Cancelled", |cx| state(&view, cx) == "Cancelled");
    assert!(cancelled.elapsed() < std::time::Duration::from_secs(1));
    assert!(loaded(&view, cx) >= 500, "the rows loaded stay");
}

#[gpui::test]
fn integers_and_reals_sort_exactly(cx: &mut TestAppContext) {
    // Around 2^53, where a real can't hold every integer, and at i64's ends.
    let text = "SELECT column1 FROM (VALUES (9007199254740993), (9007199254740992.0), \
        (9007199254740992), (9223372036854775807), (9223372036854775808.0), \
        (-9223372036854775808), (-9223372036854775808.0), (2.5), (2));";
    let (f, cx) = ran(text, cx);
    let view = settled(&f.editor, cx);
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(
        firsts(&view, cx),
        [
            "-9223372036854775808",
            "-9.223372036854776e18",
            "2",
            "2.5",
            "9007199254740992.0",
            "9007199254740992",
            "9007199254740993",
            "9223372036854775807",
            "9.223372036854776e18",
        ]
    );
    view.update(cx, |view, cx| view.cycle_sort(0, cx));
    assert_eq!(
        firsts(&view, cx),
        [
            "9.223372036854776e18",
            "9223372036854775807",
            "9007199254740993",
            "9007199254740992.0",
            "9007199254740992",
            "2.5",
            "2",
            "-9223372036854775808",
            "-9.223372036854776e18",
        ]
    );
}

#[gpui::test]
fn the_badge_follows_the_connection(cx: &mut TestAppContext) {
    let (f, cx) = ran("BEGIN;", cx);
    let view = settled(&f.editor, cx);
    assert!(
        view.read_with(cx, |view, _| view.in_transaction()),
        "in one"
    );

    // COMMIT from another editor clears this view's badge ...
    let text = "COMMIT;\nBEGIN;\nCOMMIT;";
    let r_path = f.root.join("r.sql");
    let r = super::sql_run::open_sql(&f.workbench, &r_path, text, cx);
    super::sql_run::choose_for(&r_path, &f.id, cx);
    dispatch("sql.run", cx);
    let r_view = settled(&r, cx);
    let badges = |cx: &mut VisualTestContext| {
        let q = view.read_with(cx, |view, _| view.in_transaction());
        let r = r_view.read_with(cx, |view, _| view.in_transaction());
        (q, r)
    };
    assert_eq!(badges(cx), (false, false), "committed");
    // ... and BEGIN there shows it again.
    select(&r, 8..8, cx);
    dispatch("sql.run", cx);
    settled(&r, cx);
    assert_eq!(badges(cx), (true, true), "in one again");

    // r.sql run against another connection, which isn't in one: no badge
    // on its view, while q.sql's connection still is.
    let other = f.root.join("other.db");
    sql(&other, "CREATE TABLE t (x);");
    let store = cx.update(|_, cx| crate::databases_store::store(cx));
    let id = store.update(cx, |store, cx| store.add_sqlite(other, cx));
    super::sql_run::choose_for(&r_path, &id, cx);
    select(&r, 0..0, cx);
    dispatch("sql.run", cx);
    settled(&r, cx);
    assert_eq!(badges(cx), (true, false), "another connection");
}
