//! Runs on SQLite connections: paging, order, errors, cancel, read-only,
//! hardening and transactions.

mod support;

use std::{
    thread,
    time::{Duration, Instant},
};

use fe_db::{Column, Database, DbError, Dialect, OpenOptions, PAGE, Run, RunEvent, Value};
use support::{fixture, next, open, poll, rows, to_end};

/// The events up to and including the next `StatementDone`, with its
/// `elapsed` zeroed so they compare.
fn to_done(run: &Run) -> Vec<RunEvent> {
    let mut events = Vec::new();
    loop {
        let event = zeroed(next(run));
        let done = matches!(event, RunEvent::StatementDone { .. });
        events.push(event);
        if done {
            return events;
        }
    }
}

fn zeroed(event: RunEvent) -> RunEvent {
    match event {
        RunEvent::StatementDone { changed, more, .. } => RunEvent::StatementDone {
            changed,
            elapsed: Duration::ZERO,
            more,
        },
        other => other,
    }
}

fn done(changed: Option<u64>, more: bool) -> RunEvent {
    RunEvent::StatementDone {
        changed,
        elapsed: Duration::ZERO,
        more,
    }
}

fn integers(rows: &[Vec<Value>]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.as_slice() {
            [Value::Integer(i)] => *i,
            other => panic!("not one integer: {other:?}"),
        })
        .collect()
}

#[test]
fn pages_rows_and_fetches_more() {
    let (_dir, path) = fixture(
        "CREATE TABLE t (x INTEGER);
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 1234)
         INSERT INTO t SELECT x FROM c;",
    );
    let db = open(&path, true);
    let sql = "SELECT * FROM t ORDER BY x";
    let run = db.run(sql.to_owned(), Dialect::Sqlite);

    let first = to_done(&run);
    assert_eq!(
        first[..2],
        [
            RunEvent::StatementStarted {
                index: 0,
                range: 0..sql.len()
            },
            RunEvent::Columns(vec![Column {
                name: "x".to_owned(),
                decl_type: Some("INTEGER".to_owned()),
            }]),
        ]
    );
    let page = |events: &[RunEvent]| match events {
        [RunEvent::Rows(rows), last] => (integers(rows), last.clone()),
        other => panic!("not a page: {other:?}"),
    };
    let (one, last) = page(&first[2..]);
    assert_eq!(one, (1..=500).collect::<Vec<_>>());
    assert_eq!(last, done(None, true));
    assert_eq!(PAGE, 500);

    run.fetch(500);
    let (two, last) = page(&to_done(&run));
    assert_eq!(two, (501..=1000).collect::<Vec<_>>());
    assert_eq!(last, done(None, true));

    run.fetch(500);
    let (three, last) = page(&to_done(&run));
    assert_eq!(three, (1001..=1234).collect::<Vec<_>>());
    assert_eq!(last, done(None, false));
    assert_eq!(next(&run), RunEvent::Finished);
}

#[test]
fn runs_statements_in_order_and_reports_changes() {
    let (_dir, path) = fixture("PRAGMA user_version = 1;");
    let db = open(&path, false);
    let parts = [
        "CREATE TABLE t (a INTEGER, b TEXT);",
        "INSERT INTO t VALUES (1, 'x');",
        "INSERT INTO t VALUES (2, 'y'), (3, 'z');",
        "INSERT INTO t SELECT a + 10, b FROM t;",
        "SELECT a, b FROM t ORDER BY a;",
    ];
    let sql = parts.join("\n");
    let run = db.run(sql.clone(), Dialect::Sqlite);
    let events: Vec<RunEvent> = to_end(&run).into_iter().map(zeroed).collect();

    let mut expected = Vec::new();
    let mut start = 0;
    for (index, (part, changed)) in parts.iter().zip([0, 1, 2, 3]).enumerate().take(4) {
        expected.push(RunEvent::StatementStarted {
            index,
            range: start..start + part.len(),
        });
        expected.push(done(Some(changed), false));
        start += part.len() + 1;
    }
    expected.push(RunEvent::StatementStarted {
        index: 4,
        range: start..sql.len(),
    });
    expected.push(RunEvent::Columns(vec![
        Column {
            name: "a".to_owned(),
            decl_type: Some("INTEGER".to_owned()),
        },
        Column {
            name: "b".to_owned(),
            decl_type: Some("TEXT".to_owned()),
        },
    ]));
    let row = |a: i64, b: &str| vec![Value::Integer(a), Value::Text(b.to_owned())];
    expected.push(RunEvent::Rows(vec![
        row(1, "x"),
        row(2, "y"),
        row(3, "z"),
        row(11, "x"),
        row(12, "y"),
        row(13, "z"),
    ]));
    expected.push(done(None, false));
    expected.push(RunEvent::Finished);
    assert_eq!(events, expected);
}

#[test]
fn the_first_error_ends_the_run() {
    let (_dir, path) = fixture("PRAGMA user_version = 1;");
    let db = open(&path, false);
    let run = db.run(
        "CREATE TABLE t (a); INSERT INTO nope VALUES (1); CREATE TABLE u (a);".to_owned(),
        Dialect::Sqlite,
    );
    let events: Vec<RunEvent> = to_end(&run).into_iter().map(zeroed).collect();
    assert_eq!(
        events,
        [
            RunEvent::StatementStarted {
                index: 0,
                range: 0..19
            },
            done(Some(0), false),
            RunEvent::StatementStarted {
                index: 1,
                range: 20..48
            },
            RunEvent::Error {
                index: 1,
                error: DbError::Engine {
                    code: 1,
                    message: "no such table: nope".to_owned(),
                },
            },
            RunEvent::Finished,
        ]
    );
    let tables = rows(&db, "SELECT name FROM sqlite_schema ORDER BY name");
    assert_eq!(tables, [vec![Value::Text("t".to_owned())]]);
}

#[test]
fn interrupt_cancels_a_long_statement() {
    let (_dir, path) = fixture("PRAGMA user_version = 1;");
    let db = open(&path, true);
    let run = db.run(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 1000000000)
         SELECT count(*) FROM c"
            .to_owned(),
        Dialect::Sqlite,
    );
    assert!(matches!(next(&run), RunEvent::StatementStarted { .. }));
    // Let it get going. (No `Columns` comes: that waits for the first
    // step, which the count never finishes.)
    thread::sleep(Duration::from_millis(100));

    let interrupted = Instant::now();
    db.interrupt();
    assert_eq!(
        next(&run),
        RunEvent::Error {
            index: 0,
            error: DbError::Interrupted
        }
    );
    assert_eq!(next(&run), RunEvent::Finished);
    let took = interrupted.elapsed();
    assert!(took < Duration::from_secs(1), "interrupt took {took:?}");

    assert_eq!(rows(&db, "SELECT 1"), [vec![Value::Integer(1)]]);
}

#[test]
fn read_only_refuses_writes_and_never_creates() {
    let (dir, path) = fixture("CREATE TABLE t (a); INSERT INTO t VALUES (1);");
    let before = std::fs::read(&path).unwrap();
    let db = open(&path, true);
    let run = db.run("INSERT INTO t VALUES (2)".to_owned(), Dialect::Sqlite);
    assert_eq!(
        to_end(&run)[1..],
        [
            RunEvent::Error {
                index: 0,
                error: DbError::ReadOnly
            },
            RunEvent::Finished,
        ]
    );
    assert!(!db.in_transaction());
    drop(run);
    drop(db);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    let missing = dir.path().join("missing.db");
    for read_only in [true, false] {
        match Database::open_sqlite(&missing, OpenOptions { read_only }) {
            Err(DbError::Open(message)) => assert!(!message.is_empty()),
            Err(other) => panic!("read_only {read_only}: {other:?}"),
            Ok(_) => panic!("read_only {read_only}: opened a missing file"),
        }
        assert!(!missing.exists(), "read_only {read_only}: created the file");
    }
}

#[test]
fn hardened_against_hostile_schema() {
    let (_dir, path) = fixture(
        "PRAGMA trusted_schema = ON;
         CREATE TABLE t (a);
         CREATE VIEW v AS SELECT load_extension('x') AS e;",
    );
    let db = open(&path, true);
    let run = db.run("SELECT * FROM v".to_owned(), Dialect::Sqlite);
    let events = to_end(&run);
    match &events[1..] {
        [
            RunEvent::Error {
                index: 0,
                error: DbError::Engine { message, .. },
            },
            RunEvent::Finished,
        ] => assert!(
            message.contains("unsafe use of load_extension"),
            "{message}"
        ),
        other => panic!("the view ran: {other:?}"),
    }
    assert_eq!(
        rows(&db, "PRAGMA trusted_schema"),
        [vec![Value::Integer(0)]]
    );

    // Called directly, load_extension is refused too: loading is off.
    let run = db.run("SELECT load_extension('x')".to_owned(), Dialect::Sqlite);
    match &to_end(&run)[1..] {
        [
            RunEvent::Error {
                error: DbError::Engine { message, .. },
                ..
            },
            RunEvent::Finished,
        ] => assert_eq!(message, "not authorized"),
        other => panic!("load_extension ran: {other:?}"),
    }
}

/// Runs `sql`, one statement, and gives its `StatementDone` or `Error`
/// with `in_transaction` read the moment it arrived, before `Finished`.
fn transaction_at_end(db: &Database, sql: &str) -> (RunEvent, bool) {
    let run = db.run(sql.to_owned(), Dialect::Sqlite);
    loop {
        let event = zeroed(next(&run));
        if matches!(
            event,
            RunEvent::StatementDone { .. } | RunEvent::Error { .. }
        ) {
            let seen = (event, db.in_transaction());
            assert_eq!(next(&run), RunEvent::Finished);
            return seen;
        }
    }
}

#[test]
fn transactions_are_reported() {
    let (_dir, path) = fixture("CREATE TABLE t (a UNIQUE);");
    let db = open(&path, false);
    assert!(!db.in_transaction());
    assert_eq!(
        transaction_at_end(&db, "BEGIN"),
        (done(Some(0), false), true)
    );
    let insert = transaction_at_end(&db, "INSERT INTO t VALUES (1)");
    assert_eq!(insert, (done(Some(1), false), true));
    assert_eq!(
        transaction_at_end(&db, "COMMIT"),
        (done(Some(0), false), false)
    );
    assert_eq!(rows(&db, "SELECT a FROM t"), [vec![Value::Integer(1)]]);

    // A conflict under OR ROLLBACK rolls the whole transaction back, which
    // its error already reports.
    to_end(&db.run(
        "BEGIN; INSERT INTO t VALUES (2);".to_owned(),
        Dialect::Sqlite,
    ));
    assert!(db.in_transaction());
    assert_eq!(
        transaction_at_end(&db, "INSERT OR ROLLBACK INTO t VALUES (1)"),
        (
            RunEvent::Error {
                index: 0,
                error: DbError::Engine {
                    code: 2067,
                    message: "UNIQUE constraint failed: t.a".to_owned(),
                },
            },
            false
        )
    );
    assert_eq!(rows(&db, "SELECT a FROM t"), [vec![Value::Integer(1)]]);
}

/// A write whose rows are skipped is still run to its end, so an error it
/// ends with (here a deferred foreign key, checked as the statement ends)
/// ends the run rather than being rolled back unseen.
#[test]
fn next_statement_reports_a_write_failing_at_its_end() {
    let (_dir, path) = fixture(
        "CREATE TABLE parent (id INTEGER PRIMARY KEY);
         CREATE TABLE child (x, parent REFERENCES parent (id) DEFERRABLE INITIALLY DEFERRED);",
    );
    let db = open(&path, false);
    let run = db.run(
        "PRAGMA foreign_keys = ON;
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 600)
         INSERT INTO child SELECT i, 999 FROM n RETURNING x;
         CREATE TABLE after (a);"
            .to_owned(),
        Dialect::Sqlite,
    );
    to_done(&run);
    let first = to_done(&run);
    assert!(matches!(
        first.last(),
        Some(RunEvent::StatementDone { more: true, .. })
    ));
    run.next_statement();
    assert_eq!(
        next(&run),
        RunEvent::Error {
            index: 1,
            error: DbError::Engine {
                code: 787,
                message: "FOREIGN KEY constraint failed".to_owned(),
            },
        }
    );
    assert_eq!(next(&run), RunEvent::Finished);
    assert_eq!(
        rows(&db, "SELECT count(*) FROM child"),
        [vec![Value::Integer(0)]]
    );
    assert_eq!(
        rows(&db, "SELECT name FROM sqlite_schema WHERE name = 'after'"),
        Vec::<Vec<Value>>::new()
    );
}

const FOREVER: &str =
    "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 1000000000)
     SELECT count(*) FROM c";

/// Waits for the run's channel to close (the worker done with it), which
/// must take less than a second.
fn closes_within_a_second(run: &Run) {
    poll(Duration::from_secs(1), "the statement kept running", || {
        matches!(
            run.events.try_recv(),
            Err(async_channel::TryRecvError::Closed)
        )
        .then_some(())
    });
}

/// An interrupt that comes before the statement's first step, which
/// `sqlite3_interrupt` alone loses (SQLite clears its flag as a statement
/// starts), still stops it: at every delay from none to a few
/// milliseconds after the run starts.
#[test]
fn interrupt_before_the_first_step_isnt_lost() {
    let (_dir, path) = fixture("PRAGMA user_version = 1;");
    let db = open(&path, true);
    for i in 0..40u32 {
        let run = db.run(FOREVER.to_owned(), Dialect::Sqlite);
        thread::sleep(Duration::from_micros(u64::from(i) * 100));
        let interrupted = Instant::now();
        db.interrupt();
        let events = to_end(&run);
        assert!(
            events.contains(&RunEvent::Error {
                index: 0,
                error: DbError::Interrupted
            }),
            "delay {i}: {events:?}"
        );
        let took = interrupted.elapsed();
        assert!(took < Duration::from_secs(1), "delay {i}: took {took:?}");
    }
    assert_eq!(rows(&db, "SELECT 1"), [vec![Value::Integer(1)]]);
}

/// Dropping a run stops its statement (no `sqlite3_interrupt` is involved,
/// so this is the run's own flag), and a schema read queued behind it
/// comes promptly. Dropping an older run doesn't touch the one that
/// replaced it.
#[test]
fn dropping_a_busy_run_stops_it() {
    let (_dir, path) = fixture("CREATE TABLE t (a);");
    let db = open(&path, true);
    let run = db.run(FOREVER.to_owned(), Dialect::Sqlite);
    assert!(matches!(next(&run), RunEvent::StatementStarted { .. }));
    thread::sleep(Duration::from_millis(50));
    let schema = db.schema();
    let dropped = Instant::now();
    drop(run);
    let schema = futures::executor::block_on(schema).unwrap();
    assert!(dropped.elapsed() < Duration::from_secs(1));
    assert_eq!(schema.databases[0].tables[0].name, "t");

    let old = db.run("SELECT 1".to_owned(), Dialect::Sqlite);
    let new = db.run("SELECT 2".to_owned(), Dialect::Sqlite);
    drop(old);
    let ran: Vec<RunEvent> = to_end(&new).into_iter().map(zeroed).collect();
    assert_eq!(
        ran[2..],
        [
            RunEvent::Rows(vec![vec![Value::Integer(2)]]),
            done(None, false),
            RunEvent::Finished
        ]
    );
}

/// Dropping the database stops a statement executing and ends the worker,
/// though the run lives on.
#[test]
fn dropping_the_database_stops_its_worker() {
    let (_dir, path) = fixture("PRAGMA user_version = 1;");
    let db = open(&path, true);
    let run = db.run(FOREVER.to_owned(), Dialect::Sqlite);
    assert!(matches!(next(&run), RunEvent::StatementStarted { .. }));
    drop(db);
    closes_within_a_second(&run);
}

/// An `INSERT … RETURNING` of 1,000 rows that has sent its first page and
/// holds the rest (its changes all made), then a statement after it.
fn paused_write(db: &Database) -> Run {
    let run = db.run(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
         INSERT INTO t SELECT i FROM n RETURNING a;
         CREATE TABLE after (a);"
            .to_owned(),
        Dialect::Sqlite,
    );
    let first = to_done(&run);
    assert!(
        matches!(
            first.last(),
            Some(RunEvent::StatementDone { more: true, .. })
        ),
        "{first:?}"
    );
    run
}

/// Neither the write nor the statement after it took effect.
fn rolled_back(db: &Database, how: &str) {
    assert_eq!(
        rows(db, "SELECT count(*) FROM t"),
        [vec![Value::Integer(0)]],
        "{how}"
    );
    assert_eq!(
        rows(db, "SELECT name FROM sqlite_schema WHERE name = 'after'"),
        Vec::<Vec<Value>>::new(),
        "{how}"
    );
}

/// Ending a write that holds rows rolls its changes back, which letting go
/// of its cursor would have committed: by interrupt, by a new run, by
/// dropping the run and by dropping the database.
#[test]
fn ending_a_paused_write_rolls_it_back() {
    let (_dir, path) = fixture("CREATE TABLE t (a);");
    let interrupted = [
        RunEvent::Error {
            index: 0,
            error: DbError::Interrupted,
        },
        RunEvent::Finished,
    ];
    let db = open(&path, false);

    let run = paused_write(&db);
    db.interrupt();
    assert_eq!(to_end(&run), interrupted);
    assert!(!db.in_transaction());
    rolled_back(&db, "interrupted");

    let run = paused_write(&db);
    // `rolled_back`'s own run replaces it.
    rolled_back(&db, "replaced");
    assert_eq!(to_end(&run), interrupted);

    drop(paused_write(&db));
    rolled_back(&db, "Run dropped");

    let run = paused_write(&db);
    drop(db);
    closes_within_a_second(&run);
    rolled_back(&open(&path, false), "Database dropped");
}

/// A statement's columns are read once it has stepped, by when SQLite has
/// prepared it again for a schema another connection changed.
#[test]
fn columns_are_read_after_a_schema_change() {
    let (_dir, path) = fixture("CREATE TABLE t (a, b); INSERT INTO t VALUES (1, 2);");
    let db = open(&path, true);
    // Its schema is read now, and goes stale with the ALTER.
    assert_eq!(
        rows(&db, "SELECT * FROM t"),
        [vec![Value::Integer(1), Value::Integer(2)]]
    );
    let writer = open(&path, false);
    rows(&writer, "ALTER TABLE t ADD COLUMN c DEFAULT 3");

    let run = db.run("SELECT * FROM t".to_owned(), Dialect::Sqlite);
    let events = to_end(&run);
    let names = |columns: &[Column]| columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    match &events[1..] {
        [
            RunEvent::Columns(columns),
            RunEvent::Rows(rows),
            RunEvent::StatementDone { more: false, .. },
            RunEvent::Finished,
        ] => {
            assert_eq!(names(columns), ["a", "b", "c"]);
            assert_eq!(
                rows,
                &[vec![
                    Value::Integer(1),
                    Value::Integer(2),
                    Value::Integer(3)
                ]]
            );
        }
        other => panic!("{other:?}"),
    }
}
