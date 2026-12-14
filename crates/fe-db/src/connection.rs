//! A database connection, engine-neutral: requests go to a worker thread
//! that owns the connection, and what a run produces comes back as
//! [`RunEvent`]s on a channel the caller polls. Nothing blocks the caller's
//! thread. Being message passing, the engine could move behind a sidecar
//! process with no change to callers.
//!
//! # Runs
//!
//! [`Database::run`] splits its SQL with [`statements`](crate::statements)
//! and runs each statement in turn, as [`RunEvent`]s:
//!
//! - `StatementStarted`, then for a statement that returns rows `Columns`
//!   and a first page of up to [`PAGE`] rows as `Rows`, then
//!   `StatementDone` with `more` saying whether rows remain. The worker then
//!   holds the cursor: [`Run::fetch`] asks for the next page (another `Rows`
//!   and `StatementDone`), and [`Run::next_statement`] drops the rest and goes
//!   on. Dropping the [`Run`], a new run or [`Database::interrupt`] ends it.
//!   `Columns` comes once the statement's first step has run, as SQLite
//!   may prepare it again then for a schema another connection changed; a
//!   statement that fails at that step sends only its `Error`.
//! - A statement that writes and returns rows (`INSERT … RETURNING`) has
//!   made its changes by its first page. Ending it while it holds rows
//!   interrupts it, which rolls them back (with the transaction it's in, as
//!   any interrupted write does in SQLite), rather than letting it commit.
//! - A statement that returns no rows reports how many rows it changed.
//! - The first error ends the run: `Error`, then `Finished`. An interrupt is
//!   an error, [`DbError::Interrupted`].
//!
//! Each run ends with `Finished`, unless the worker is gone.

use std::{
    fmt,
    future::Future,
    ops::Range,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use crate::{Dialect, schema::Schema, sqlite, value::Column, value::Row};

/// How many rows a page holds: the first page of a result set, and the
/// default for [`Run::fetch`].
pub const PAGE: usize = 500;

/// How a database is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenOptions {
    /// The engine itself refuses writes ([`DbError::ReadOnly`]). Off, the
    /// file is opened for reading and writing. A missing file is never
    /// created either way.
    pub read_only: bool,
}

impl Default for OpenOptions {
    /// Read-only.
    fn default() -> Self {
        OpenOptions { read_only: true }
    }
}

/// Why something failed. The strings are the engine's, verbatim: the UI
/// words its own messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbError {
    /// The database couldn't be opened, or isn't one.
    Open(String),
    /// The engine refused a statement: its (extended) result code and
    /// message.
    Engine { code: i32, message: String },
    /// [`Database::interrupt`], or a new run, stopped the statement.
    Interrupted,
    /// A write on a read-only connection.
    ReadOnly,
    /// The connection's worker is gone.
    Closed,
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Open(message) | DbError::Engine { message, .. } => f.write_str(message),
            DbError::Interrupted => f.write_str("interrupted"),
            DbError::ReadOnly => f.write_str("read-only"),
            DbError::Closed => f.write_str("closed"),
        }
    }
}

impl std::error::Error for DbError {}

/// What a run produces, in order. See the module doc.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEvent {
    /// Statement `index` (0-based) of the run starts; `range` is its byte
    /// range in the run's SQL.
    StatementStarted { index: usize, range: Range<usize> },
    /// The statement returns rows, with these columns, as of its first
    /// step.
    Columns(Vec<Column>),
    /// A page of rows.
    Rows(Vec<Row>),
    /// The statement is done, or a page of it is. `changed` is how many rows
    /// a statement that returns none inserted, updated or deleted, and `None`
    /// for one that returns rows. `elapsed` is the time the engine spent on
    /// it so far, waits for [`Run::fetch`] aside. `more` says whether rows
    /// remain for [`Run::fetch`].
    StatementDone {
        changed: Option<u64>,
        elapsed: Duration,
        more: bool,
    },
    /// Statement `index` failed, which ends the run.
    Error { index: usize, error: DbError },
    /// The run is over.
    Finished,
}

/// A request to the worker.
pub(crate) enum Request {
    Run {
        id: u64,
        sql: String,
        dialect: Dialect,
        events: async_channel::Sender<RunEvent>,
        /// Set once the run is to stop: interrupted, replaced or dropped.
        /// The worker checks it between statements and, through a progress
        /// handler, while a statement executes.
        cancel: Arc<AtomicBool>,
        /// Set for [`Run::session_only`].
        session: Arc<AtomicBool>,
    },
    Fetch {
        id: u64,
        rows: usize,
    },
    NextStatement {
        id: u64,
    },
    /// Wakes the worker to see run `id`'s cancel flag, should it be holding
    /// the run's rows.
    Cancel {
        id: u64,
    },
    /// The [`Database`] is gone: the worker ends, though a [`Run`] lives on.
    Close,
    Schema {
        reply: async_channel::Sender<Result<Schema, DbError>>,
    },
}

/// Stops the statement executing if it's the run with this cancel flag.
pub(crate) type Interrupt = Box<dyn Fn(&Arc<AtomicBool>) + Send + Sync>;

/// What the caller keeps of the worker.
pub(crate) struct Handle {
    pub requests: mpsc::Sender<Request>,
    /// Stops the statement the worker is executing, from any thread, when
    /// it's the run with this cancel flag: never a schema read or a later
    /// run, which `sqlite3_interrupt` alone would stop as readily.
    pub interrupt: Interrupt,
    /// Whether the connection is in a transaction, as of the last statement.
    pub in_transaction: Arc<AtomicBool>,
}

/// The latest run: its id and cancel flag.
type Current = Option<(u64, Arc<AtomicBool>)>;

/// An open database: a handle to the worker thread that owns the
/// connection. Dropping it interrupts any statement and ends the worker,
/// and so the connection; a [`Run`] left over then gets no more events.
pub struct Database {
    handle: Handle,
    next_run: AtomicU64,
    current: Mutex<Current>,
}

impl Database {
    /// Opens the SQLite database at `path`, hardened against a hostile file
    /// (`src/sqlite.rs` says how). Blocks until it's open, which takes as
    /// long as reading the header (or up to the busy timeout, should another
    /// process hold the file locked).
    pub fn open_sqlite(path: &Path, options: OpenOptions) -> Result<Database, DbError> {
        Ok(Database {
            handle: sqlite::spawn(path, options)?,
            next_run: AtomicU64::new(0),
            current: Mutex::new(None),
        })
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Cancels the latest run, if any. Only it can be going: each run
    /// cancels the one before.
    fn cancel(&self, current: &Current) {
        if let Some((id, cancel)) = current {
            cancel.store(true, Ordering::Release);
            (self.handle.interrupt)(cancel);
            let _ = self.handle.requests.send(Request::Cancel { id: *id });
        }
    }

    /// Starts a run of `sql`. A run already going is interrupted first.
    pub fn run(&self, sql: String, dialect: Dialect) -> Run {
        let mut current = self.current();
        self.cancel(&current);
        let id = self.next_run.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        *current = Some((id, Arc::clone(&cancel)));
        let (tx, events) = async_channel::unbounded();
        let session = Arc::new(AtomicBool::new(false));
        let request = Request::Run {
            id,
            sql,
            dialect,
            events: tx,
            cancel: Arc::clone(&cancel),
            session: Arc::clone(&session),
        };
        if let Err(mpsc::SendError(Request::Run { events: tx, .. })) =
            self.handle.requests.send(request)
        {
            let _ = tx.try_send(RunEvent::Error {
                index: 0,
                error: DbError::Closed,
            });
            let _ = tx.try_send(RunEvent::Finished);
        }
        Run {
            events,
            id,
            cancel,
            session,
            requests: self.handle.requests.clone(),
        }
    }

    /// Runs one statement afresh to hand every row of its result to a
    /// callback ([`RunAll::each`]). As [`Database::run`] does, it interrupts
    /// a run already going, and [`Database::interrupt`] cancels it.
    pub fn run_all(&self, sql: String) -> RunAll {
        RunAll(self.run(sql, Dialect::Sqlite))
    }

    /// The connection's schema, read on the worker once any statement it
    /// holds or runs is done.
    pub fn schema(&self) -> impl Future<Output = Result<Schema, DbError>> + use<> {
        let (reply, rx) = async_channel::bounded(1);
        let sent = self.handle.requests.send(Request::Schema { reply }).is_ok();
        async move {
            if !sent {
                return Err(DbError::Closed);
            }
            rx.recv().await.unwrap_or(Err(DbError::Closed))
        }
    }

    /// Ends the run going, if any: a statement executing stops with
    /// [`DbError::Interrupted`], as does one holding rows, and so does a
    /// run not yet started. Thread-safe.
    pub fn interrupt(&self) {
        let current = self.current();
        self.cancel(&current);
    }

    /// Whether the connection is in a transaction (not autocommitting), as
    /// of the last statement it ran. It's up to date by the time that
    /// statement's `StatementDone` or `Error` is sent.
    pub fn in_transaction(&self) -> bool {
        self.handle.in_transaction.load(Ordering::Acquire)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        let current = self.current();
        self.cancel(&current);
        let _ = self.handle.requests.send(Request::Close);
    }
}

/// One run of statements, from [`Database::run`]. Dropping it ends the run:
/// a statement executing stops, and a later run isn't touched.
pub struct Run {
    /// The run's [`RunEvent`]s, ending with `Finished`.
    pub events: async_channel::Receiver<RunEvent>,
    id: u64,
    cancel: Arc<AtomicBool>,
    session: Arc<AtomicBool>,
    requests: mpsc::Sender<Request>,
}

impl Run {
    /// Whether a statement of this run, as far as its events say, depends on
    /// what another connection to the same file wouldn't have: TEMP tables,
    /// views or triggers, an attached database, a `PRAGMA` set that changes
    /// what queries return, or its reading a `PRAGMA` or one of the
    /// connection's counters (`changes()` and the like). Running it again
    /// elsewhere could then give other rows. It's up to date for a statement
    /// by the time its `Columns` is sent.
    pub fn session_only(&self) -> bool {
        self.session.load(Ordering::Acquire)
    }

    /// Asks for up to `rows` (at least one) more of the current result set,
    /// when the last `StatementDone` said there were `more`.
    pub fn fetch(&self, rows: usize) {
        let _ = self.requests.send(Request::Fetch { id: self.id, rows });
    }

    /// Drops the rest of the current result set and goes on to the next
    /// statement. A statement that writes (`INSERT … RETURNING`, say) is run
    /// to its end first, unsent, so an error it ends with still ends the
    /// run.
    pub fn next_statement(&self) {
        let _ = self.requests.send(Request::NextStatement { id: self.id });
    }
}

/// What [`RunAll::each`] hands its callback.
#[derive(Debug)]
pub enum Batch<'a> {
    /// The columns, once, before any rows.
    Columns(&'a [Column]),
    /// The next page, of up to [`PAGE`] rows.
    Rows(&'a [Row]),
}

/// Why a [`RunAll`] stopped short.
#[derive(Debug)]
pub enum RunAllError {
    /// The statement failed, was interrupted, or the worker is gone.
    Db(DbError),
    /// The callback's error.
    Write(std::io::Error),
}

impl fmt::Display for RunAllError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunAllError::Db(error) => error.fmt(f),
            RunAllError::Write(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RunAllError {}

/// A run to the end of a result set, from [`Database::run_all`]. Dropping it,
/// or the future [`RunAll::each`] gives, ends the run.
pub struct RunAll(Run);

impl RunAll {
    /// Fetches page after page, each handed to `batch` before the next is
    /// asked for, so a result is never all in memory. Gives how many rows
    /// there were.
    pub async fn each(
        self,
        mut batch: impl FnMut(Batch<'_>) -> std::io::Result<()>,
    ) -> Result<u64, RunAllError> {
        let run = self.0;
        let mut total = 0;
        loop {
            let Ok(event) = run.events.recv().await else {
                return Err(RunAllError::Db(DbError::Closed));
            };
            match event {
                RunEvent::Columns(columns) => {
                    batch(Batch::Columns(&columns)).map_err(RunAllError::Write)?;
                }
                RunEvent::Rows(rows) => {
                    batch(Batch::Rows(&rows)).map_err(RunAllError::Write)?;
                    total += rows.len() as u64;
                }
                RunEvent::StatementDone { more: true, .. } => run.fetch(PAGE),
                RunEvent::Error { error, .. } => return Err(RunAllError::Db(error)),
                RunEvent::Finished => return Ok(total),
                RunEvent::StatementStarted { .. } | RunEvent::StatementDone { .. } => {}
            }
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.requests.send(Request::Cancel { id: self.id });
    }
}
