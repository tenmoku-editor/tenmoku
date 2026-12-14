//! Read-only and production connections (T2411): writes refused before they
//! run, or asked about, and the commands that set the flags. Also the schema
//! and results fixes carried from T2410.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::{
    draw, run_command,
    sql_run::{Fixture, choose, dispatch, opened, results, select, settled, state},
    toasts,
};
use crate::{
    databases_panel::Node,
    databases_store::{self, Connection, DatabasesStore},
    query_results_view::{QueryResultsView, Source},
    terminal_panel::terminal_tabs_tests::until,
};

const NAMES: &str = "SELECT name FROM users;";

fn store(cx: &mut VisualTestContext) -> Entity<DatabasesStore> {
    cx.update(|_, cx| databases_store::store(cx))
}

fn connection(f: &Fixture, cx: &mut VisualTestContext) -> Connection {
    store(cx).read_with(cx, |store, _| store.connection(&f.id).cloned().unwrap())
}

fn set_read_only(f: &Fixture, on: bool, cx: &mut VisualTestContext) {
    store(cx).update(cx, |store, cx| store.set_read_only(&f.id, on, cx));
    draw(cx);
}

fn set_production(f: &Fixture, cx: &mut VisualTestContext) {
    store(cx).update(cx, |store, cx| store.set_production(&f.id, true, cx));
    draw(cx);
}

/// A fixture with `text`'s connection chosen.
fn chosen<'a>(text: &str, cx: &'a mut TestAppContext) -> (Fixture, &'a mut VisualTestContext) {
    let (f, cx) = opened(text, false, cx);
    choose(&f, cx);
    (f, cx)
}

fn db(f: &Fixture) -> PathBuf {
    f.root.join("shop.db")
}

/// Replaces the editor's text with `text` and runs all of it.
fn run_all(f: &Fixture, text: &str, cx: &mut VisualTestContext) {
    f.editor.update(cx, |editor, cx| {
        let len = editor.model().text().to_string().len();
        editor.select_and_reveal(0..len, cx);
    });
    cx.simulate_input(text);
    select(&f.editor, 0..text.len(), cx);
    dispatch("sql.run", cx);
}

/// Runs `text`, and waits for it to be over.
fn ran(f: &Fixture, text: &str, cx: &mut VisualTestContext) -> Entity<QueryResultsView> {
    run_all(f, text, cx);
    settled(&f.editor, cx)
}

fn names(f: &Fixture, cx: &mut VisualTestContext) -> Vec<String> {
    let view = ran(f, NAMES, cx);
    view.read_with(cx, |view, cx| view.shown_rows(cx).concat())
}

#[gpui::test]
fn read_only_refuses_before_running(cx: &mut TestAppContext) {
    let (f, cx) = chosen("SELECT 1; DELETE FROM users;", cx);
    set_read_only(&f, true, cx);
    let before = std::fs::read(db(&f)).unwrap();
    let len = "SELECT 1; DELETE FROM users;".len();
    select(&f.editor, 0..len, cx);
    dispatch("sql.run", cx);
    let view = settled(&f.editor, cx);
    assert_eq!(
        state(&view, cx),
        "This connection is read-only: statement 2 is a DELETE"
    );
    view.read_with(cx, |view, _| {
        assert!(view.column_names().is_empty(), "the SELECT didn't run");
        assert_eq!(view.first_line(), "DELETE FROM users;");
    });
    assert_eq!(std::fs::read(db(&f)).unwrap(), before);

    for (text, refused) in [
        ("DROP TABLE users;", "statement 1 is a DROP TABLE"),
        (
            "DROP /* (old) */ -- 'x'\n TABLE \"users\";",
            "statement 1 is a DROP TABLE",
        ),
        ("UPDATE users SET name = 'x';", "statement 1 is an UPDATE"),
        ("CREATE TEMP TABLE t (x);", "statement 1 is a CREATE TABLE"),
        (
            "WITH a AS (SELECT 'update') DELETE FROM users;",
            "statement 1 is a DELETE",
        ),
        ("frobnicate;", "statement 1 is an unknown statement"),
    ] {
        let view = ran(&f, text, cx);
        assert_eq!(
            state(&view, cx),
            format!("This connection is read-only: {refused}")
        );
    }
    assert_eq!(std::fs::read(db(&f)).unwrap(), before);
}

#[gpui::test]
fn reads_run_on_read_only(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_read_only(&f, true, cx);
    assert_eq!(names(&f, cx), ["ada", "bo", "cy"]);
    let view = ran(&f, "PRAGMA table_info(users);", cx);
    view.read_with(cx, |view, cx| assert_eq!(view.shown_rows(cx).len(), 2));
}

#[gpui::test]
fn production_asks_and_cancel_runs_nothing(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_production(&f, cx);
    let before = std::fs::read(db(&f)).unwrap();
    let update = "UPDATE users SET name = 'x' WHERE id > 0";
    run_all(&f, update, cx);
    let (title, detail) = cx.pending_prompt().expect("asked");
    assert_eq!(title, "Run on production?");
    assert_eq!(detail, format!("shop\n{update}"));
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    let shown = cx.update(|_, cx| {
        crate::query_results_view::view_of(&Source::Editor(f.editor.entity_id()), cx)
    });
    assert!(shown.is_none(), "nothing ran");
    assert_eq!(std::fs::read(db(&f)).unwrap(), before);

    dispatch("sql.run", cx);
    cx.simulate_prompt_answer("Run");
    cx.run_until_parked();
    let view = settled(&f.editor, cx);
    assert_eq!(state(&view, cx), "3 rows changed");
    assert_eq!(names(&f, cx), ["x", "x", "x"]);
}

#[gpui::test]
fn destructive_statements_are_listed_first(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_production(&f, cx);
    run_all(
        &f,
        "INSERT INTO users (name) VALUES ('d');\n\
         SELECT 1;\n\
         UPDATE users SET name = 'e' WHERE id = 1;\n\
         DELETE FROM users;\n\
         INSERT INTO users (name)\nVALUES ('f');\n\
         UPDATE users SET name = 'g';\n\
         ALTER TABLE users DROP COLUMN name;\n\
         DROP TABLE users;",
        cx,
    );
    let (_, detail) = cx.pending_prompt().expect("asked");
    assert_eq!(
        detail.lines().collect::<Vec<_>>(),
        [
            "shop",
            "DELETE without WHERE: DELETE FROM users",
            "UPDATE without WHERE: UPDATE users SET name = 'g'",
            "ALTER TABLE … DROP: ALTER TABLE users DROP COLUMN name",
            "DROP TABLE: DROP TABLE users",
            "INSERT INTO users (name) VALUES ('d')",
            "and 2 more",
        ]
    );
    cx.simulate_prompt_answer("Cancel");
}

#[gpui::test]
fn production_reads_dont_ask(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_production(&f, cx);
    assert_eq!(names(&f, cx), ["ada", "bo", "cy"]);
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn toggles_persist_and_reopen(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    run_command("database.toggle_read_only", cx);
    assert!(connection(&f, cx).read_only);
    // Opened read-only.
    assert_eq!(names(&f, cx), ["ada", "bo", "cy"]);

    run_command("database.toggle_read_only", cx);
    assert!(!connection(&f, cx).read_only);
    let view = ran(&f, "INSERT INTO users (name) VALUES ('di');", cx);
    assert_eq!(state(&view, cx), "1 row changed");

    run_command("database.toggle_production", cx);
    cx.update(|_, cx| databases_store::forget_store(cx));
    let reloaded = connection(&f, cx);
    assert!(reloaded.production && !reloaded.read_only);
}

#[gpui::test]
fn the_toggles_act_on_the_panels_selection(cx: &mut TestAppContext) {
    let (f, cx) = opened("", false, cx);
    run_command("database.show", cx);
    let panel = f.workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).databases().cloned().unwrap()
    });
    panel.update(cx, |panel, cx| {
        panel.select(&Node::Connection(f.id.clone()), cx);
    });
    run_command("database.toggle_production", cx);
    assert!(connection(&f, cx).production);
    let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
    assert_eq!(rows, ["shop [production]"]);
}

#[gpui::test]
fn making_writable_waits_for_the_running_query(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_read_only(&f, true, cx);
    run_all(
        &f,
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c;",
        cx,
    );
    let view = results(&Source::Editor(f.editor.entity_id()), cx);
    run_command("database.toggle_read_only", cx);
    assert_eq!(toasts(&f.workbench, cx), ["Waiting for the running query"]);
    cx.executor().advance_clock(Duration::from_secs(1));
    draw(cx);
    assert!(connection(&f, cx).read_only, "still running");

    view.update(cx, |view, cx| view.cancel(cx));
    until(cx, "writable", |cx| {
        cx.executor().advance_clock(Duration::from_millis(100));
        !connection(&f, cx).read_only
    });
}

#[gpui::test]
fn a_transaction_survives_turning_read_only(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    ran(&f, "BEGIN; INSERT INTO users (name) VALUES ('di');", cx);
    set_read_only(&f, true, cx);
    // Still the connection the transaction is on.
    ran(&f, "COMMIT;", cx);
    assert_eq!(names(&f, cx), ["ada", "bo", "cy", "di"]);
}

/// Runs all of `text` up to where its database is being opened.
fn run_unopened(f: &Fixture, text: &str, cx: &mut VisualTestContext) {
    f.editor.update(cx, |editor, cx| {
        let len = editor.model().text().to_string().len();
        editor.select_and_reveal(0..len, cx);
    });
    cx.simulate_input(text);
    select(&f.editor, 0..text.len(), cx);
    let context = ContextStack::new()
        .with(ContextFrame::new("workbench"))
        .with(ContextFrame::new("editor").flag("sql"));
    let run = RunCommand(Invocation::of("sql.run").unwrap().context(context));
    // No `draw`, which would run the open.
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
}

const DELETE: &str = "DELETE FROM users;";

#[gpui::test]
fn turning_read_only_while_the_database_opens_refuses(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    let before = std::fs::read(db(&f)).unwrap();
    run_unopened(&f, DELETE, cx);
    store(cx).update(cx, |store, cx| store.set_read_only(&f.id, true, cx));
    let view = settled(&f.editor, cx);
    assert_eq!(
        state(&view, cx),
        "This connection is read-only: statement 1 is a DELETE"
    );
    assert_eq!(std::fs::read(db(&f)).unwrap(), before);
}

#[gpui::test]
fn turning_production_while_the_database_opens_asks(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    let before = std::fs::read(db(&f)).unwrap();
    for (answer, left) in [("Cancel", 3), ("Run", 0)] {
        store(cx).update(cx, |store, cx| store.set_production(&f.id, false, cx));
        run_unopened(&f, DELETE, cx);
        store(cx).update(cx, |store, cx| store.set_production(&f.id, true, cx));
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "asked");
        assert_eq!(std::fs::read(db(&f)).unwrap(), before);
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        let view = settled(&f.editor, cx);
        match left {
            3 => assert_eq!(state(&view, cx), "Cancelled"),
            _ => assert_eq!(state(&view, cx), "3 rows changed"),
        }
        assert_eq!(names(&f, cx).len(), left);
    }
}

#[gpui::test]
fn turning_read_only_after_confirming_refuses(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    set_production(&f, cx);
    let before = std::fs::read(db(&f)).unwrap();
    run_all(&f, DELETE, cx);
    cx.simulate_prompt_answer("Run");
    store(cx).update(cx, |store, cx| store.set_read_only(&f.id, true, cx));
    let view = settled(&f.editor, cx);
    assert!(view.read_with(cx, |view, _| view.failed()));
    assert_eq!(std::fs::read(db(&f)).unwrap(), before);
}

/// Whether the connection's schema, as last read, has `table` in database
/// `db`.
fn has_table(f: &Fixture, db: &str, table: &str, cx: &mut VisualTestContext) -> bool {
    store(cx).read_with(cx, |store, _| {
        (store.schema(&f.id).into_iter())
            .flat_map(|schema| &schema.databases)
            .filter(|shown| shown.name == db)
            .any(|shown| shown.tables.iter().any(|t| t.name == table))
    })
}

fn load_schema(f: &Fixture, cx: &mut VisualTestContext) {
    store(cx).update(cx, |store, cx| store.load(&f.id, cx));
    until(cx, "the schema", |cx| has_table(f, "main", "users", cx));
}

#[gpui::test]
fn the_schema_shows_what_the_run_connection_sees(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    load_schema(&f, cx);
    ran(&f, "CREATE TEMP TABLE scratch (x);", cx);
    until(cx, "the TEMP table", |cx| {
        has_table(&f, "temp", "scratch", cx)
    });
    let other = f.root.join("other.db");
    super::databases_panel::sql(&other, "CREATE TABLE far (x);");
    ran(
        &f,
        &format!("ATTACH '{}' AS aux;", other.to_string_lossy()),
        cx,
    );
    until(cx, "the attached table", |cx| {
        has_table(&f, "aux", "far", cx)
    });

    ran(&f, "BEGIN;", cx);
    ran(&f, "CREATE TABLE pending (x);", cx);
    until(cx, "the uncommitted table", |cx| {
        has_table(&f, "main", "pending", cx)
    });
    ran(&f, "COMMIT;", cx);
    ran(&f, "BEGIN; CREATE TABLE undone (x);", cx);
    until(cx, "the uncommitted table", |cx| {
        has_table(&f, "main", "undone", cx)
    });
    ran(&f, "ROLLBACK;", cx);
    until(cx, "the rollback", |cx| {
        !has_table(&f, "main", "undone", cx) && has_table(&f, "main", "pending", cx)
    });
}

#[gpui::test]
fn a_rerun_before_the_events_still_refreshes_the_schema(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    load_schema(&f, cx);
    // Open, so the next run starts without waiting.
    ran(&f, "SELECT 1;", cx);
    run_all(&f, "CREATE TABLE unseen (x);", cx);
    // Committed, by the file, while nothing has read the run's events.
    let deadline = Instant::now() + Duration::from_secs(5);
    let committed = || {
        let bytes = std::fs::read(db(&f)).unwrap();
        bytes.windows(12).any(|w| w == b"TABLE unseen")
    };
    while !committed() {
        assert!(Instant::now() < deadline, "not committed");
        std::thread::sleep(Duration::from_millis(5));
    }
    run_all(&f, "SELECT 2;", cx);
    until(cx, "the new table", |cx| {
        has_table(&f, "main", "unseen", cx)
    });
}

#[gpui::test]
fn a_later_pages_error_ends_the_paging(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    let view = ran(
        &f,
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 600) \
         SELECT CASE WHEN x > 501 THEN abs(-9223372036854775808) ELSE x END FROM c;",
        cx,
    );
    let near_end = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            view.table().update(cx, |_, cx| {
                cx.emit(fe_ui::DataTableEvent::NearEnd);
            });
        });
        draw(cx);
    };
    near_end(cx);
    until(cx, "the error", |cx| state(&view, cx) == "integer overflow");
    near_end(cx);
    assert_eq!(state(&view, cx), "integer overflow");
}

#[gpui::test]
fn signed_zeros_sort_as_equals(cx: &mut TestAppContext) {
    let (f, cx) = chosen("", cx);
    let view = ran(&f, "VALUES (0.0), (0), (-0.0);", cx);
    let shown =
        |cx: &mut VisualTestContext| view.read_with(cx, |view, cx| view.shown_rows(cx).concat());
    let loaded = shown(cx);
    for _ in 0..2 {
        view.update(cx, |view, cx| view.cycle_sort(0, cx));
        assert_eq!(shown(cx), loaded);
    }
}
