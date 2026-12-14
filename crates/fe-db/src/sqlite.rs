//! The SQLite engine: a worker thread per [`Database`](crate::Database) that
//! owns the `rusqlite::Connection` and any statement holding rows, serving
//! [`Request`]s in order.
//!
//! # Hardening
//!
//! A `.db` file from a cloned repo or a download is untrusted input, as much
//! as the code beside it: its schema is SQL that runs when it's queried. A
//! view or trigger can call functions, a hostile header or b-tree can try to
//! corrupt memory through a write, and SQLite's own features can reach
//! outside the file. So every connection is opened:
//!
//! - with `SQLITE_DBCONFIG_DEFENSIVE` on, which refuses writes that could
//!   corrupt the file (`PRAGMA writable_schema`, writing shadow tables,
//!   `journal_mode=OFF` and the like);
//! - with `SQLITE_DBCONFIG_TRUSTED_SCHEMA` off, so a view, trigger, default
//!   or index in the file can only call functions marked innocuous, never
//!   `load_extension()` or another with side effects;
//! - with extension loading off (SQLite's default, which nothing here turns
//!   on: rusqlite's `load_extension` feature isn't enabled);
//! - without `SQLITE_OPEN_CREATE`, so a missing path is an error, never a new
//!   empty file, and read-only with `SQLITE_OPEN_READ_ONLY`, so the engine
//!   itself refuses writes;
//! - without `SQLITE_OPEN_URI`, so a path is a file name and never a URI with
//!   options;
//! - with a 2 s busy timeout, so a file another process is writing waits
//!   briefly and then errors rather than hanging the worker.
//!
//! A hostile schema can also name a column with bytes that aren't UTF-8,
//! which rusqlite's column accessors panic on; result columns are read
//! inside `catch_unwind`, and such a name reads as U+FFFD.

use std::{
    borrow::Cow,
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use kiln_l10n::verbatim;
use rusqlite::{
    Connection, ErrorCode, OpenFlags, Rows, Statement,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    types::ValueRef,
};

use crate::{
    Dialect,
    connection::{DbError, Handle, OpenOptions, PAGE, Request, RunEvent},
    schema::{ColumnInfo, Index, Schema, SchemaDb, Table},
    statements,
    statements::Lexer,
    value::{Column, Row, Value},
};

/// How long a statement waits for another connection's lock.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// How many virtual machine instructions run between looks at the
/// running run's cancel flag.
const PROGRESS_OPS: i32 = 1000;

/// The cancel flag of the run the worker is on, as its progress handler
/// sees it.
type Active = Arc<Mutex<Option<Arc<AtomicBool>>>>;

/// Opens the database and starts its worker.
pub(crate) fn spawn(path: &Path, options: OpenOptions) -> Result<Handle, DbError> {
    let mut conn = open(path, options)?;
    let interrupt = conn.get_interrupt_handle();
    // A cancel that comes before a statement's first step would be lost to
    // `sqlite3_interrupt` alone, which SQLite clears as the statement starts:
    // the run's own flag, looked at while it executes, can't be.
    let active: Active = Arc::default();
    let watched = Arc::clone(&active);
    conn.progress_handler(
        PROGRESS_OPS,
        Some(move || {
            let active = watched.lock().unwrap_or_else(PoisonError::into_inner);
            active
                .as_ref()
                .is_some_and(|cancel| cancel.load(Ordering::Acquire))
        }),
    )
    .map_err(|e| DbError::Open(message(&e)))?;
    let watch: Arc<Watch> = Arc::default();
    let watching = Arc::clone(&watch);
    conn.authorizer(Some(move |action: AuthContext<'_>| {
        watching.see(&action);
        Authorization::Allow
    }))
    .map_err(|e| DbError::Open(message(&e)))?;
    // `sqlite3_interrupt` stops whatever the connection is executing, so
    // it's only called while that's the run being cancelled, under the lock
    // the worker takes to move on from it: a run that's over or not yet
    // started can't stop a schema read or the run after it.
    let running = Arc::clone(&active);
    let interrupt = move |cancel: &Arc<AtomicBool>| {
        let running = running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.as_ref().is_some_and(|run| Arc::ptr_eq(run, cancel)) {
            interrupt.interrupt();
        }
    };
    let in_transaction = Arc::new(AtomicBool::new(false));
    let (requests, rx) = mpsc::channel();
    let worker = Worker {
        conn,
        inbox: Inbox {
            rx,
            deferred: VecDeque::new(),
            closed: false,
        },
        in_transaction: Arc::clone(&in_transaction),
        active,
        watch,
    };
    thread::Builder::new()
        .name(verbatim!("fe-db sqlite").to_owned())
        .spawn(move || worker.serve())
        .map_err(|e| DbError::Open(e.to_string()))?;
    Ok(Handle {
        requests,
        interrupt: Box::new(interrupt),
        in_transaction,
    })
}

/// Opens and hardens a connection (see the module doc), and reads the
/// schema's version, so a file that isn't a database fails here.
fn open(path: &Path, options: OpenOptions) -> Result<Connection, DbError> {
    let access = if options.read_only {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let open_error = |e: rusqlite::Error| DbError::Open(message(&e));
    let conn = Connection::open_with_flags(path, flags).map_err(open_error)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .map_err(open_error)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
        .map_err(open_error)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(open_error)?;
    conn.query_row(verbatim!("PRAGMA schema_version"), [], |_| Ok(()))
        .map_err(open_error)?;
    Ok(conn)
}

/// The engine's message for an error, verbatim.
fn message(error: &rusqlite::Error) -> String {
    match error {
        rusqlite::Error::SqliteFailure(_, Some(message)) => message.clone(),
        other => other.to_string(),
    }
}

/// An error from running a statement as a [`DbError`].
fn db_error(error: &rusqlite::Error) -> DbError {
    match error {
        rusqlite::Error::SqliteFailure(e, _) => match e.code {
            ErrorCode::OperationInterrupted => DbError::Interrupted,
            ErrorCode::ReadOnly => DbError::ReadOnly,
            _ => DbError::Engine {
                code: e.extended_code.into(),
                message: message(error),
            },
        },
        other => DbError::Engine {
            code: rusqlite::ffi::SQLITE_ERROR,
            message: message(other),
        },
    }
}

/// The worker's requests, with those it has read but put off until the
/// run going is done.
struct Inbox {
    rx: mpsc::Receiver<Request>,
    deferred: VecDeque<Request>,
    /// The [`Database`](crate::Database) is gone.
    closed: bool,
}

/// What a run in progress hears from its caller.
enum Signal {
    Fetch(usize),
    NextStatement,
    /// Cancelled, or the [`Database`](crate::Database) is gone.
    Stop,
}

impl Inbox {
    /// The next request to serve: a deferred one, else one from the
    /// channel, waiting for it. `None` once the [`Database`](crate::Database)
    /// is gone.
    fn next(&mut self) -> Option<Request> {
        if self.closed {
            return None;
        }
        let request = self.deferred.pop_front().or_else(|| self.rx.recv().ok());
        if let Some(Request::Close) | None = request {
            self.closed = true;
            return None;
        }
        request
    }

    /// The next signal for run `id`, waiting for one when `wait`. A request
    /// that isn't for the run (a schema read, the next run) is deferred; one
    /// for an earlier run is dropped.
    fn signal(&mut self, id: u64, wait: bool) -> Option<Signal> {
        loop {
            let request = if wait {
                self.rx.recv().ok()
            } else {
                match self.rx.try_recv() {
                    Ok(request) => Some(request),
                    Err(mpsc::TryRecvError::Empty) => return None,
                    Err(mpsc::TryRecvError::Disconnected) => None,
                }
            };
            match request {
                None | Some(Request::Close) => {
                    self.closed = true;
                    return Some(Signal::Stop);
                }
                Some(Request::Cancel { id: run }) if run == id => return Some(Signal::Stop),
                Some(Request::Fetch { id: run, rows }) if run == id => {
                    return Some(Signal::Fetch(rows));
                }
                Some(Request::NextStatement { id: run }) if run == id => {
                    return Some(Signal::NextStatement);
                }
                Some(
                    Request::Fetch { .. } | Request::NextStatement { .. } | Request::Cancel { .. },
                ) => {}
                // A new run cancels this one first, so this only keeps it
                // in order.
                Some(later @ (Request::Run { .. } | Request::Schema { .. })) => {
                    self.deferred.push_back(later);
                }
            }
        }
    }
}

struct Worker {
    conn: Connection,
    inbox: Inbox,
    in_transaction: Arc<AtomicBool>,
    active: Active,
    watch: Arc<Watch>,
}

impl Worker {
    fn serve(mut self) {
        while let Some(request) = self.inbox.next() {
            match request {
                Request::Run {
                    id,
                    sql,
                    dialect,
                    events,
                    cancel,
                    session,
                } => {
                    self.set_active(Some(Arc::clone(&cancel)));
                    let mut run = RunState {
                        conn: &self.conn,
                        inbox: &mut self.inbox,
                        in_transaction: &self.in_transaction,
                        id,
                        cancel: &cancel,
                        events: &events,
                        watch: &self.watch,
                        session: &session,
                    };
                    run.run(&sql, dialect);
                    self.set_active(None);
                    let _ = events.try_send(RunEvent::Finished);
                }
                Request::Schema { reply } => {
                    let _ = reply
                        .try_send(read_schema(&self.conn, &self.watch).map_err(|e| db_error(&e)));
                }
                // For a run that's over.
                Request::Fetch { .. }
                | Request::NextStatement { .. }
                | Request::Cancel { .. }
                | Request::Close => {}
            }
        }
    }

    fn set_active(&self, cancel: Option<Arc<AtomicBool>>) {
        *self.active.lock().unwrap_or_else(PoisonError::into_inner) = cancel;
    }
}

/// One run on the worker.
struct RunState<'a> {
    conn: &'a Connection,
    inbox: &'a mut Inbox,
    in_transaction: &'a AtomicBool,
    id: u64,
    cancel: &'a AtomicBool,
    events: &'a async_channel::Sender<RunEvent>,
    watch: &'a Watch,
    session: &'a AtomicBool,
}

/// How a statement ended.
enum Outcome {
    /// On to the next statement.
    Next,
    /// The run is over: stopped, or its events dropped.
    End,
    /// The statement failed, which ends the run. Its `Error` goes once the
    /// statement is dropped, so that the transaction state it reports is
    /// what's left.
    Failed(DbError),
}

impl RunState<'_> {
    /// Sends `event`; false when the caller has dropped the run's events.
    fn send(&self, event: RunEvent) -> bool {
        self.events.try_send(event).is_ok()
    }

    /// Updates [`Database::in_transaction`](crate::Database::in_transaction).
    /// Called before a `StatementDone` or `Error` is sent, so a caller who
    /// sees one sees the state as of it.
    fn publish(&self) {
        self.in_transaction
            .store(!self.conn.is_autocommit(), Ordering::Release);
    }

    fn done(&self, changed: Option<u64>, elapsed: Duration, more: bool) -> bool {
        self.publish();
        self.send(RunEvent::StatementDone {
            changed,
            elapsed,
            more,
        })
    }

    /// Whether the run has been cancelled, by its flag or by the requests
    /// that came while it ran. A fetch or a move to the next statement with
    /// no rows held means nothing.
    fn cancelled(&mut self) -> bool {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return true;
            }
            match self.inbox.signal(self.id, false) {
                None => return false,
                Some(Signal::Stop) => return true,
                Some(Signal::Fetch(_) | Signal::NextStatement) => {}
            }
        }
    }

    fn run(&mut self, sql: &str, dialect: Dialect) {
        for (index, statement) in statements(sql, dialect).into_iter().enumerate() {
            let outcome = if self.cancelled() {
                Outcome::Failed(DbError::Interrupted)
            } else {
                let range = statement.range.clone();
                if !self.send(RunEvent::StatementStarted {
                    index,
                    range: range.clone(),
                }) {
                    return;
                }
                self.statement(&sql[range])
            };
            match outcome {
                Outcome::Next => {}
                // Letting go of a write partway may have rolled back.
                Outcome::End => return self.publish(),
                Outcome::Failed(error) => {
                    self.publish();
                    self.send(RunEvent::Error { index, error });
                    return;
                }
            }
        }
    }

    fn statement(&mut self, text: &str) -> Outcome {
        let session =
            self.watch.pragma_set.load(Ordering::Acquire) || holds_session_state(self.conn);
        // What the statement reads, not what that check did.
        self.watch.local_read.store(false, Ordering::Release);
        let started = Instant::now();
        let mut stmt = match self.conn.prepare(text) {
            Ok(stmt) => stmt,
            Err(e) => return Outcome::Failed(db_error(&e)),
        };
        if session || self.watch.local_read.load(Ordering::Acquire) {
            self.session.store(true, Ordering::Release);
        }
        if stmt.column_count() == 0 {
            let before = self.conn.total_changes();
            if let Err(e) = stmt.raw_execute() {
                return Outcome::Failed(db_error(&e));
            }
            // `sqlite3_changes` keeps the last INSERT, UPDATE or DELETE's
            // count through other statements: a statement that changed
            // nothing reports 0.
            let changed = if self.conn.total_changes() == before {
                0
            } else {
                self.conn.changes()
            };
            return if self.done(Some(changed), started.elapsed(), false) {
                Outcome::Next
            } else {
                Outcome::End
            };
        }
        self.rows(&mut stmt, started)
    }

    /// Pages out the rows of `stmt`, holding its cursor between pages.
    fn rows(&mut self, stmt: &mut Statement<'_>, started: Instant) -> Outcome {
        let writes = !stmt.readonly();
        let mut rows = stmt.raw_query();
        // The columns are read after the first step, which can prepare the
        // statement again for a schema another connection changed: those
        // from before it could name columns that are gone, and miss new
        // ones.
        let first = match rows.next() {
            Ok(Some(row)) => {
                let stmt = row.as_ref();
                let width = stmt.column_count();
                Ok(Some((columns(stmt), width, read(row, width))))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        let (names, width, first) = match first {
            Ok(Some(first)) => first,
            Ok(None) => {
                drop(rows);
                if !self.send(RunEvent::Columns(columns(stmt))) {
                    return Outcome::End;
                }
                return if self.done(None, started.elapsed(), false) {
                    Outcome::Next
                } else {
                    Outcome::End
                };
            }
            Err(e) => return Outcome::Failed(db_error(&e)),
        };
        let mut elapsed = started.elapsed();
        if !self.send(RunEvent::Columns(names)) {
            return self.abandon(&mut rows, writes, Outcome::End);
        }
        let mut want = PAGE;
        // The first row of the next page, read to know whether there is one.
        let mut ahead: Option<Row> = Some(first);
        loop {
            let started = Instant::now();
            let mut page: Vec<Row> = Vec::with_capacity(want.min(PAGE));
            page.extend(ahead.take());
            let mut error = None;
            while page.len() <= want {
                match rows.next() {
                    Ok(Some(row)) => {
                        let row = read(row, width);
                        if page.len() == want {
                            ahead = Some(row);
                            break;
                        }
                        page.push(row);
                    }
                    Ok(None) => break,
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            elapsed += started.elapsed();
            if !page.is_empty() && !self.send(RunEvent::Rows(page)) {
                return self.abandon(&mut rows, writes, Outcome::End);
            }
            if let Some(e) = error {
                return Outcome::Failed(db_error(&e));
            }
            let more = ahead.is_some();
            if !self.done(None, elapsed, more) {
                return self.abandon(&mut rows, writes, Outcome::End);
            }
            if !more {
                return Outcome::Next;
            }
            // Hold the cursor until the caller says what next.
            let signal = self.inbox.signal(self.id, true);
            match signal.unwrap_or(Signal::Stop) {
                Signal::Fetch(n) => want = n.max(1),
                // A write's end can still fail it (a deferred foreign key,
                // say), which dropping the cursor would roll back unseen:
                // run it out.
                Signal::NextStatement if writes => loop {
                    match rows.next() {
                        Ok(Some(_)) => {}
                        Ok(None) => return Outcome::Next,
                        Err(e) => return Outcome::Failed(db_error(&e)),
                    }
                },
                Signal::NextStatement => return Outcome::Next,
                Signal::Stop => {
                    let stopped = Outcome::Failed(DbError::Interrupted);
                    return self.abandon(&mut rows, writes, stopped);
                }
            }
        }
    }

    /// Lets go of a cursor partway, giving `outcome`. A write's changes are
    /// all made by its first row, and resetting it would commit them: so it
    /// is interrupted and stepped, which SQLite answers by rolling them back
    /// (an interrupt is checked as a step begins, and a running statement
    /// keeps the flag). Should the step not fail, the statement ran out,
    /// and it ends there.
    fn abandon(&self, rows: &mut Rows<'_>, writes: bool, outcome: Outcome) -> Outcome {
        if writes && rows.as_ref().is_some() {
            self.conn.get_interrupt_handle().interrupt();
            while let Ok(Some(_)) = rows.next() {}
        }
        outcome
    }
}

/// Whether the connection has a database attached or anything in TEMP:
/// state of its own that another connection to the file wouldn't see. True
/// too if that can't be read.
fn holds_session_state(conn: &Connection) -> bool {
    let read = || -> rusqlite::Result<bool> {
        let names: Vec<String> = conn
            .prepare(verbatim!("PRAGMA database_list"))?
            .query_map([], |row| Ok(text(row.get_ref(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        if names.iter().any(|name| name != "main" && name != "temp") {
            return Ok(true);
        }
        // TEMP is listed once it's been used; reading it before would open
        // it.
        if !names.iter().any(|name| name == "temp") {
            return Ok(false);
        }
        conn.query_row(
            verbatim!("SELECT EXISTS(SELECT 1 FROM temp.sqlite_schema)"),
            [],
            |row| row.get(0),
        )
    };
    read().unwrap_or(true)
}

/// What the connection's authorizer notes as statements are prepared. It
/// refuses nothing.
#[derive(Default)]
struct Watch {
    /// The statement being prepared reads what's the connection's own: a
    /// `PRAGMA`, directly or as a `pragma_…` table, or one of its counters.
    local_read: AtomicBool,
    /// A `PRAGMA` that changes what queries return has been set.
    pragma_set: AtomicBool,
    /// The TEMP trigger [`fires`] is asking after, and whether it was seen.
    probe: Mutex<Option<String>>,
    probed: AtomicBool,
}

impl Watch {
    fn see(&self, context: &AuthContext<'_>) {
        /// The functions that answer for the connection's own past.
        const COUNTERS: &[&str] = &["last_insert_rowid", "changes", "total_changes"];
        /// The pragmas that change a query's rows or column names.
        const SHAPING: &[&str] = &[
            "case_sensitive_like",
            "reverse_unordered_selects",
            "full_column_names",
            "short_column_names",
        ];
        let is_one_of =
            |name: &str, names: &[&str]| names.iter().any(|n| name.eq_ignore_ascii_case(n));
        let local = match context.action {
            AuthAction::Function { function_name } => is_one_of(function_name, COUNTERS),
            AuthAction::Read { table_name, .. } => {
                let name = table_name.to_ascii_lowercase();
                // `sqlite_stmt` lists the connection's own statements.
                name.starts_with("pragma_") || name == "sqlite_stmt"
            }
            AuthAction::Pragma {
                pragma_name,
                pragma_value,
            } => {
                if pragma_value.is_some() && is_one_of(pragma_name, SHAPING) {
                    self.pragma_set.store(true, Ordering::Release);
                }
                true
            }
            _ => false,
        };
        if local {
            self.local_read.store(true, Ordering::Release);
        }
        let probe = self.probe.lock().unwrap_or_else(PoisonError::into_inner);
        if probe.is_some() && context.accessor == probe.as_deref() {
            self.probed.store(true, Ordering::Release);
        }
    }
}

/// A row's values, the first `width` of them.
fn read(row: &rusqlite::Row<'_>, width: usize) -> Row {
    (0..width)
        .map(|i| row.get_ref(i).map_or(Value::Null, value))
        .collect()
}

/// A result set's columns. A name that isn't UTF-8, which rusqlite panics
/// on, reads as U+FFFD with no declared type.
fn columns(stmt: &Statement<'_>) -> Vec<Column> {
    let all = catch_unwind(AssertUnwindSafe(|| {
        stmt.columns()
            .map(|c| Column {
                name: c.name().to_owned(),
                decl_type: c.decl_type().map(str::to_owned),
            })
            .collect::<Vec<_>>()
    }));
    all.unwrap_or_else(|_| {
        (0..stmt.column_count())
            .map(|i| Column {
                name: catch_unwind(AssertUnwindSafe(|| stmt.column_name(i).map(str::to_owned)))
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_else(|| char::REPLACEMENT_CHARACTER.to_string()),
                decl_type: None,
            })
            .collect()
    })
}

fn value(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Integer(i),
        ValueRef::Real(r) => Value::Real(r),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

/// `value` as text, lossily; empty for `NULL` or a number.
fn text(v: ValueRef<'_>) -> String {
    match v {
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) => String::new(),
    }
}

/// `name` as a quoted SQL identifier.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `text` as an SQL string literal.
fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `PRAGMA "<db>".<pragma>('<arg>')`'s rows, each through `row`. A PRAGMA
/// statement, not the `pragma_…` table-valued functions, which a table of
/// that name in the file would shadow; the names are quoted, never bound
/// as identifiers.
fn pragma<T>(
    conn: &Connection,
    db: &str,
    pragma: &str,
    arg: &str,
    row: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    let sql = format!("PRAGMA {}.{pragma}({})", quoted(db), literal(arg));
    conn.prepare(&sql)?.query_map([], row)?.collect()
}

fn integer(row: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<i64> {
    Ok(row.get_ref(i)?.as_i64_or_null()?.unwrap_or(0))
}

/// Reads the schema: every database in `PRAGMA database_list`, and in
/// each, its tables and views (not `sqlite_%` internals) and their
/// columns, indexes and triggers.
fn read_schema(conn: &Connection, watch: &Watch) -> rusqlite::Result<Schema> {
    // seq, name, file; in seq order.
    let names: Vec<String> = conn
        .prepare(verbatim!("PRAGMA database_list"))?
        .query_map([], |row| Ok(text(row.get_ref(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut databases = Vec::with_capacity(names.len());
    let mut triggers = Vec::new();
    for name in names {
        let (db, found) = read_db(conn, name)?;
        triggers.extend(found.into_iter().map(|trigger| (databases.len(), trigger)));
        databases.push(db);
    }
    for (db, trigger) in triggers {
        let target = if databases[db].name.eq_ignore_ascii_case("temp") {
            temp_target(conn, watch, &databases, &trigger)
        } else {
            Some(db)
        };
        if let Some(table) = target.and_then(|db| table_mut(&mut databases[db], &trigger.on)) {
            table.triggers.push(trigger.name);
        }
    }
    for db in &mut databases {
        for table in db.tables.iter_mut().chain(&mut db.views) {
            table.triggers.sort();
        }
    }
    Ok(Schema { databases })
}

/// A trigger as `sqlite_schema` has it: its name, its table's (`tbl_name`)
/// and its SQL.
struct TriggerRow {
    name: String,
    on: String,
    sql: String,
}

/// Database `name`'s tables and views, their triggers not yet among them,
/// and its triggers.
fn read_db(conn: &Connection, name: String) -> rusqlite::Result<(SchemaDb, Vec<TriggerRow>)> {
    let sql = format!(
        "SELECT type, name, tbl_name, sql FROM {}.sqlite_schema \
         WHERE type IN ('table', 'view', 'trigger') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
         ORDER BY name",
        quoted(&name)
    );
    let objects: Vec<(String, TriggerRow)> = conn
        .prepare(&sql)?
        .query_map([], |row| {
            Ok((
                text(row.get_ref(0)?),
                TriggerRow {
                    name: text(row.get_ref(1)?),
                    on: text(row.get_ref(2)?),
                    sql: text(row.get_ref(3)?),
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut db = SchemaDb {
        name,
        ..SchemaDb::default()
    };
    let mut triggers = Vec::new();
    for (kind, object) in objects {
        let view = match kind.as_str() {
            "view" => true,
            "table" => false,
            _ => {
                triggers.push(object);
                continue;
            }
        };
        let table = Table {
            columns: read_columns(conn, &db.name, &object.name).unwrap_or_default(),
            indexes: if view {
                Vec::new()
            } else {
                read_indexes(conn, &db.name, &object.name).unwrap_or_default()
            },
            name: object.name,
            triggers: Vec::new(),
        };
        if view {
            db.views.push(table);
        } else {
            db.tables.push(table);
        }
    }
    Ok((db, triggers))
}

/// The table or view `name` in `db`, compared as SQLite compares names:
/// ignoring ASCII case.
fn table_mut<'a>(db: &'a mut SchemaDb, name: &str) -> Option<&'a mut Table> {
    db.tables
        .iter_mut()
        .chain(&mut db.views)
        .find(|table| table.name.eq_ignore_ascii_case(name))
}

/// Which database a TEMP trigger's table is in. Only a TEMP trigger can be
/// on another database's table, and `sqlite_schema` keeps no record of
/// which: its `ON` clause names it (`ON aux.t`), or else the name was
/// resolved when the trigger was made, maybe before a table or view that
/// now shadows it. So where several databases have the name, SQLite is
/// asked which one's statements run the trigger. Failing that, the table is
/// found as SQLite finds an unqualified name, TEMP first, then `main`, then
/// the attached databases in order.
fn temp_target(
    conn: &Connection,
    watch: &Watch,
    databases: &[SchemaDb],
    trigger: &TriggerRow,
) -> Option<usize> {
    if let Some(db) = trigger_database(&trigger.sql) {
        return databases
            .iter()
            .position(|d| d.name.eq_ignore_ascii_case(&db));
    }
    let temp = databases
        .iter()
        .position(|d| d.name.eq_ignore_ascii_case("temp"));
    let main = databases
        .iter()
        .position(|d| d.name.eq_ignore_ascii_case("main"));
    let rest = (0..databases.len()).filter(|i| Some(*i) != temp && Some(*i) != main);
    let named: Vec<(usize, &Table)> = (temp.into_iter().chain(main).chain(rest))
        .filter_map(|db| {
            let found = databases[db].tables.iter().chain(&databases[db].views);
            let table = found
                .into_iter()
                .find(|table| table.name.eq_ignore_ascii_case(&trigger.on))?;
            Some((db, table))
        })
        .collect();
    let bound = (named.len() > 1)
        .then(|| {
            (named.iter())
                .find(|(db, table)| fires(conn, watch, &databases[*db].name, table, &trigger.name))
        })
        .flatten();
    bound.or_else(|| named.first()).map(|(db, _)| *db)
}

/// Whether a statement changing `db`'s `table` would run TEMP trigger
/// `trigger`: each kind is prepared, never run, with the authorizer watching
/// for actions the trigger's program is compiled to take.
fn fires(conn: &Connection, watch: &Watch, db: &str, table: &Table, trigger: &str) -> bool {
    let ask = |name: Option<String>| {
        *watch.probe.lock().unwrap_or_else(PoisonError::into_inner) = name;
    };
    watch.probed.store(false, Ordering::Release);
    ask(Some(trigger.to_owned()));
    let target = format!("{}.{}", quoted(db), quoted(&table.name));
    let set: Vec<String> = (table.columns.iter())
        .filter(|column| !column.hidden)
        .map(|column| format!("{0} = {0}", quoted(&column.name)))
        .collect();
    let probes = [
        format!("DELETE FROM {target}"),
        format!("INSERT INTO {target} DEFAULT VALUES"),
        format!("UPDATE {target} SET {}", set.join(", ")),
    ];
    for probe in probes {
        // A view takes only the changes it has triggers for: the others
        // fail to prepare.
        let _ = conn.prepare(&probe);
    }
    ask(None);
    watch.probed.load(Ordering::Acquire)
}

/// The database a `CREATE TRIGGER` statement's `ON` clause names, if it
/// names one: the `aux` of `ON aux.t`. `ON` is a keyword, never a bare
/// name, so its first appearance as a word is the clause.
fn trigger_database(sql: &str) -> Option<String> {
    let mut tokens = Lexer::new(sql, Dialect::Sqlite);
    tokens.find(|token| token.is_word(sql, "ON"))?;
    let first = tokens.next()?;
    let dot = tokens.next()?;
    if !dot.is_punct(sql, b'.') {
        return None;
    }
    first.name(sql).map(Cow::into_owned)
}

fn read_columns(conn: &Connection, db: &str, table: &str) -> rusqlite::Result<Vec<ColumnInfo>> {
    // cid, name, type, notnull, dflt_value, pk, hidden; in cid order.
    pragma(conn, db, verbatim!("table_xinfo"), table, |row| {
        let default = row.get_ref(4)?;
        Ok(ColumnInfo {
            name: text(row.get_ref(1)?),
            decl_type: text(row.get_ref(2)?),
            not_null: integer(row, 3)? != 0,
            default: (!matches!(default, ValueRef::Null)).then(|| text(default)),
            primary_key: u32::try_from(integer(row, 5)?).unwrap_or(0),
            hidden: integer(row, 6)? == 1,
        })
    })
}

fn read_indexes(conn: &Connection, db: &str, table: &str) -> rusqlite::Result<Vec<Index>> {
    // seq, name, unique, origin, partial.
    let mut list = pragma(conn, db, verbatim!("index_list"), table, |row| {
        Ok((
            text(row.get_ref(1)?),
            integer(row, 2)? != 0,
            text(row.get_ref(3)?),
        ))
    })?;
    list.retain(|(_, _, origin)| origin != "pk");
    list.sort();
    list.into_iter()
        .map(|(name, unique, _)| {
            // seqno, cid, name, desc, coll, key; in seqno order.
            let columns = pragma(conn, db, verbatim!("index_xinfo"), &name, |row| {
                let key = integer(row, 5)? != 0;
                Ok(key.then_some(text(row.get_ref(2)?)))
            })?;
            Ok(Index {
                name,
                unique,
                columns: columns.into_iter().flatten().collect(),
            })
        })
        .collect()
}
