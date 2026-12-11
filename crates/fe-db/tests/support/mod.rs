//! What the fe-db SQLite tests share: fixture files, opening them, and
//! waiting on a run's events with a deadline, so a hung worker fails a test
//! rather than hanging it.

// Each test binary uses some of these.
#![allow(dead_code)]

use std::{
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use fe_db::{Database, Dialect, OpenOptions, Row, Run, RunEvent};

/// How long a test waits for an event before it fails.
pub(crate) const WAIT: Duration = Duration::from_secs(10);

/// A database file `name` in `dir`, made by `sql` on a plain rusqlite
/// connection (none of fe-db's hardening).
pub(crate) fn file(dir: &Path, name: &str, sql: &str) -> PathBuf {
    let path = dir.join(name);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(sql).unwrap();
    path
}

/// A database file made by `sql`, in a temp dir that lives as long as the
/// returned guard.
pub(crate) fn fixture(sql: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "fixture.db", sql);
    (dir, path)
}

pub(crate) fn open(path: &Path, read_only: bool) -> Database {
    match Database::open_sqlite(path, OpenOptions { read_only }) {
        Ok(db) => db,
        Err(e) => panic!("open {}: {e:?}", path.display()),
    }
}

/// Polls `ready` until it gives a value, failing with `what` once `within`
/// has passed.
pub(crate) fn poll<T>(within: Duration, what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what} within {within:?}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The run's next event.
pub(crate) fn next(run: &Run) -> RunEvent {
    poll(WAIT, "no event", || run.events.try_recv().ok())
}

/// The run's events up to and including its `Finished`.
pub(crate) fn to_end(run: &Run) -> Vec<RunEvent> {
    let mut events = Vec::new();
    loop {
        let event = next(run);
        let finished = event == RunEvent::Finished;
        events.push(event);
        if finished {
            return events;
        }
    }
}

/// The rows a run of `sql` returns, failing on an error.
pub(crate) fn rows(db: &Database, sql: &str) -> Vec<Row> {
    let run = db.run(sql.to_owned(), Dialect::Sqlite);
    let mut rows = Vec::new();
    for event in to_end(&run) {
        match event {
            RunEvent::Rows(page) => rows.extend(page),
            RunEvent::Error { error, .. } => panic!("{sql}: {error:?}"),
            _ => {}
        }
    }
    rows
}
