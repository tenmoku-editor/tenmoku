//! The results of running SQL ([`crate::sql_run`]) against a saved
//! connection: a pane item below its source editor, or below the active
//! pane for a table the Databases panel opened.
//!
//! - **One a source.** A view follows one source, an editor or a table
//!   ([`Source`]): a rerun shows in the same view, wherever it was moved.
//!   It has no path and isn't kept in saved layouts. Its title is
//!   "Results: q.sql", or "Results: users".
//! - **Header.** The connection's name and badges; the statement's first
//!   line, cut to [`FIRST_LINE`] characters; the run's state ("Running…
//!   1.2 s" with Cancel, ticking once a second, "12 rows · 4 ms", "500 rows
//!   · more", "3 rows changed", "Cancelled", or the engine's message on the
//!   error tint, numbered when the run had several statements); "In
//!   transaction" while the connection is in one.
//! - **Result sets.** A run whose statements return several shows a
//!   segment for each ("1: SELECT … users"); statements that return no rows
//!   are summed in one line ("2 statements changed 5 rows"). Only the
//!   run's last statement keeps its cursor: an earlier one with more rows
//!   than its first page is cut there, so the statements after it run.
//! - **The grid** is a [`DataTable`] of the shown set's loaded rows, each
//!   numbered: NULL muted, numbers right-aligned, text cut at [`TEXT_CAP`]
//!   bytes, a blob as `<blob 1.2 KB>`. Scrolling near its end fetches
//!   another [`fe_db::PAGE`] rows while there are more, up to [`ROW_CAP`]
//!   rows, where a note says so and the cursor is let go.
//! - **Sorting.** A header click sorts the loaded rows by its column,
//!   ascending, descending, then not: stably, numbers before text before
//!   blobs, NULLs last. While more rows remain the header says only the
//!   loaded rows are sorted.
//! - **Schema changes.** As a statement that changed the schema (`CREATE`,
//!   `ALTER`, `DROP` …) or ended a transaction is done, and again once its
//!   run is over, its connection's schema is read again, so the Databases
//!   panel shows the change.
//! - **Production.** A production connection's header is in the warning
//!   tone.
//! - **Refused.** A run its read-only connection refused shows why, on the
//!   error tint, and no results.

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::HashMap,
    future::Future,
    ops::Range,
    path::{Path, PathBuf},
    pin::Pin,
    rc::Rc,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use fe_db::{Column, Database, DbError, Dialect, Effect, PAGE, Row, Run, RunEvent, Value};
use fe_ui::{
    ActiveTheme as _, BadgeTone, Button, CellStyle, DataTable, DataTableEvent, SegmentedControl,
    SortState, TableCell, TableLook, TableModel,
};
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable, Global, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::PaneItem;

use crate::{
    databases_store::{self, Connection},
    sql_run::{self, Verdict},
};

/// The most rows a result set loads.
pub(crate) const ROW_CAP: usize = 100_000;

/// The most bytes of a text value a cell shows.
pub(crate) const TEXT_CAP: usize = 4 * 1024;

/// The most characters of the statement's first line the header shows.
pub(crate) const FIRST_LINE: usize = 80;

/// What a view shows the results of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// The SQL editor run from.
    Editor(EntityId),
    /// A table or view the Databases panel opened: connection id,
    /// database, name.
    Table {
        connection: String,
        db: String,
        table: String,
    },
}

/// The views open, by source, so a rerun finds its own.
#[derive(Default)]
struct Views(HashMap<Source, WeakEntity<QueryResultsView>>);

impl Global for Views {}

/// The view of `source`, if one is open.
pub(crate) fn view_of(source: &Source, cx: &App) -> Option<Entity<QueryResultsView>> {
    cx.try_global::<Views>()?.0.get(source)?.upgrade()
}

/// Whether a statement is running against connection `id`, from any view.
pub(crate) fn run_in_progress(id: &str, cx: &App) -> bool {
    (cx.try_global::<Views>().into_iter())
        .flat_map(|views| views.0.values().filter_map(WeakEntity::upgrade))
        .any(|view| {
            let view = view.read(cx);
            matches!(view.state, State::Running(_))
                && view.connection.as_ref().is_some_and(|c| c.id == id)
        })
}

/// Where a run is.
#[derive(Clone, Debug, PartialEq)]
enum State {
    /// Since then: opening the database, or running a statement.
    Running(Instant),
    /// No statement runs: the run is over, or its last statement holds
    /// more rows for the asking.
    Done,
    Cancelled,
    /// Statement `index` failed with the engine's message.
    Failed {
        index: usize,
        message: String,
    },
    /// Nothing ran: statement `index` writes, on a read-only connection.
    Refused {
        index: usize,
        message: String,
    },
}

/// The rows one statement returned.
struct ResultSet {
    /// The statement's index in the run.
    index: usize,
    columns: Rc<[Column]>,
    /// Loaded so far.
    rows: Rc<RefCell<Vec<Row>>>,
    /// More remain to fetch.
    more: bool,
    /// Rows remained, but a later statement ran, or the cap was reached,
    /// so they won't be fetched.
    cut: bool,
    elapsed: Duration,
}

/// The grid's rows: a result set's loaded rows, in `order` if sorted.
#[derive(Default)]
pub(crate) struct ResultRows {
    columns: Rc<[Column]>,
    rows: Rc<RefCell<Vec<Row>>>,
    /// Indices into `rows`, sorted; all of them in order when `None`.
    order: Option<Rc<[usize]>>,
    name: SharedString,
}

impl ResultRows {
    fn row(&self, row: usize) -> usize {
        match &self.order {
            Some(order) => order.get(row).copied().unwrap_or(row),
            None => row,
        }
    }
}

impl TableModel for ResultRows {
    fn column_count(&self) -> usize {
        self.columns.len()
    }

    fn header(&self, column: usize) -> SharedString {
        (self.columns.get(column))
            .map(|c| SharedString::from(c.name.clone()))
            .unwrap_or_default()
    }

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn cell(&self, row: usize, column: usize) -> TableCell {
        let rows = self.rows.borrow();
        match rows.get(self.row(row)).and_then(|row| row.get(column)) {
            Some(value) => cell(value),
            None => TableCell::default(),
        }
    }

    /// The row's number, from 1, as loaded.
    fn row_label(&self, row: usize) -> Option<SharedString> {
        Some((self.row(row) + 1).to_string().into())
    }

    fn row_labels_heading(&self) -> Option<SharedString> {
        Some(verbatim!("#").into())
    }

    fn accessible_name(&self, _: &App) -> SharedString {
        self.name.clone()
    }
}

/// How a value is drawn: NULL muted, numbers right-aligned, text cut at
/// [`TEXT_CAP`] bytes, a blob by its size.
pub(crate) fn cell(value: &Value) -> TableCell {
    match value {
        Value::Null => TableCell {
            text: verbatim!("NULL").into(),
            style: CellStyle::Muted,
        },
        Value::Integer(n) => TableCell {
            text: n.to_string().into(),
            style: CellStyle::Number,
        },
        Value::Real(x) => TableCell {
            text: format!("{x:?}").into(),
            style: CellStyle::Number,
        },
        Value::Text(text) => {
            if text.len() <= TEXT_CAP {
                return TableCell::new(text.clone());
            }
            let mut end = TEXT_CAP;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            TableCell::new(format!("{}…", &text[..end]))
        }
        Value::Blob(bytes) => TableCell {
            text: blob(bytes.len()),
            style: CellStyle::Muted,
        },
    }
}

/// A blob of `len` bytes: `<blob 1.2 KB>`.
fn blob(len: usize) -> SharedString {
    let n = len as f64;
    match len {
        0..1_000 => tr!("workbench-sql-results-blob-bytes", size = len),
        1_000..1_000_000 => {
            tr!(
                "workbench-sql-results-blob-kb",
                size = format!("{:.1}", n / 1e3)
            )
        }
        _ => tr!(
            "workbench-sql-results-blob-mb",
            size = format!("{:.1}", n / 1e6)
        ),
    }
}

/// How two values sort: numbers by value, before text, before blobs, then
/// NULLs.
fn compare(a: &Value, b: &Value) -> Ordering {
    fn rank(value: &Value) -> u8 {
        match value {
            Value::Integer(_) | Value::Real(_) => 0,
            Value::Text(_) => 1,
            Value::Blob(_) => 2,
            Value::Null => 3,
        }
    }
    match (a, b) {
        (Value::Integer(x), Value::Integer(y)) => x.cmp(y),
        (Value::Integer(x), Value::Real(y)) => integer_real(*x, *y),
        (Value::Real(x), Value::Integer(y)) => integer_real(*y, *x).reverse(),
        // `-0.0` equals `0.0`, as each does the integer 0.
        (Value::Real(x), Value::Real(y)) if x == y => Ordering::Equal,
        (Value::Real(x), Value::Real(y)) => x.total_cmp(y),
        (Value::Text(x), Value::Text(y)) => x.cmp(y),
        (Value::Blob(x), Value::Blob(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// How integer `n` compares with real `x`, exactly: no rounding of `n` to
/// a real, which above 2^53 would make unequal values equal. A NaN, which
/// SQLite doesn't store, sorts after every number.
fn integer_real(n: i64, x: f64) -> Ordering {
    // 2^63, the first real past every i64.
    const END: f64 = 9_223_372_036_854_775_808.0;
    if x.is_nan() || x >= END {
        return Ordering::Less;
    }
    if x < -END {
        return Ordering::Greater;
    }
    // In range, so its whole part is an exact i64.
    let whole = x.trunc();
    n.cmp(&(whole as i64)).then_with(|| {
        // Equal whole parts: the fraction decides.
        let fraction = x - whole;
        0.0_f64.partial_cmp(&fraction).unwrap_or(Ordering::Equal)
    })
}

/// `n` with its thousands grouped: `1,234`.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (k, digit) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A duration as the header says it: `4 ms`, or `1.2 s` from a second.
fn duration(elapsed: Duration) -> SharedString {
    match elapsed.as_millis() {
        ms @ 0..1_000 => tr!("workbench-sql-results-ms", ms = ms as u64),
        _ => tr!(
            "workbench-sql-results-seconds",
            seconds = format!("{:.1}", elapsed.as_secs_f64())
        ),
    }
}

/// `text` cut to `max` characters, with an ellipsis if it was.
pub(crate) fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// A run's statement as a segment names it: `1: SELECT … users`, its
/// number then its first and last words.
fn segment(number: usize, statement: &str) -> SharedString {
    let words: Vec<&str> = (statement.split_whitespace())
        .map(|word| word.trim_end_matches(';'))
        .filter(|word| !word.is_empty())
        .collect();
    match words.as_slice() {
        [first, .., last] => tr!(
            "workbench-sql-results-set",
            number = number,
            first = cut(first, 24),
            last = cut(last, 24)
        ),
        words => tr!(
            "workbench-sql-results-set-short",
            number = number,
            statement = cut(&words.join(" "), 48)
        ),
    }
}

/// The run going, or the last.
struct Live {
    /// `None` until the database is open, and once the run is over.
    run: Option<Run>,
    /// The store's, which closes it.
    database: Option<Weak<Database>>,
    /// A page asked for and not yet come.
    fetching: bool,
    _task: Task<()>,
    ticker: Task<()>,
}

/// What a run does once its database is open.
enum Step {
    /// It's started: its events.
    Run(async_channel::Receiver<RunEvent>),
    /// The connection changed: wait for this database instead.
    Reopen(Task<Option<Result<Arc<Database>, DbError>>>),
    /// The connection turned production: run only if this says to.
    Ask(Pin<Box<dyn Future<Output = bool>>>),
    /// Nothing runs.
    Stop,
}

/// What [`QueryResultsView::run`] runs.
pub(crate) struct Request {
    pub(crate) connection: Connection,
    pub(crate) sql: String,
    /// The connection's database, being opened.
    pub(crate) database: Task<Option<Result<Arc<Database>, DbError>>>,
    /// The user said to run it on production.
    pub(crate) confirmed: bool,
}

/// A run's results, as a pane item. See the module's docs.
pub(crate) struct QueryResultsView {
    /// The source file's name, or the table's.
    name: String,
    /// The source's file, to tell views of files with one name apart.
    path: Option<PathBuf>,
    connection: Option<Connection>,
    sql: String,
    /// Each statement's bytes in `sql`.
    statements: Vec<Range<usize>>,
    state: State,
    /// The statement running, or the last that ran.
    current: usize,
    sets: Vec<ResultSet>,
    /// How many statements returned no rows, and the rows they changed.
    changed: (usize, u64),
    /// The set shown, by index in `sets`.
    shown: usize,
    sort: Option<(usize, SortState)>,
    row_cap: usize,
    live: Option<Live>,
    table: Entity<DataTable<ResultRows>>,
    _subscriptions: Vec<Subscription>,
}

impl QueryResultsView {
    pub(crate) fn new(
        source: Source,
        name: String,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table = cx.new(|cx| {
            let mut table = DataTable::new(verbatim!("sql-results"), ResultRows::default(), cx);
            table.set_look(TableLook::from_theme(cx), cx);
            table
        });
        let store = databases_store::store(cx);
        let subscriptions = vec![
            cx.subscribe_in(&table, window, Self::table_event),
            // The connection's name and flags, as they change.
            cx.observe(&store, |view, store, cx| {
                let Some(shown) = &view.connection else {
                    return;
                };
                if let Some(now) = store.read(cx).connection(&shown.id)
                    && now != shown
                {
                    view.connection = Some(now.clone());
                    cx.notify();
                }
            }),
        ];
        let this = cx.weak_entity();
        let views = &mut cx.default_global::<Views>().0;
        views.retain(|_, view| view.upgrade().is_some());
        views.insert(source, this);
        Self {
            name,
            path,
            connection: None,
            sql: String::new(),
            statements: Vec::new(),
            state: State::Done,
            current: 0,
            sets: Vec::new(),
            changed: (0, 0),
            shown: 0,
            sort: None,
            row_cap: ROW_CAP,
            live: None,
            table,
            _subscriptions: subscriptions,
        }
    }

    /// Runs `request`, in place of the run shown, which is let go.
    pub(crate) fn run(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let Request {
            connection,
            sql,
            mut database,
            mut confirmed,
        } = request;
        self.reset(connection, sql, State::Running(Instant::now()), cx);
        let task = cx.spawn_in(window, async move |view, cx| {
            let events = loop {
                let opened = database.await;
                let step = view.update_in(cx, |view, window, cx| {
                    view.opened(opened, confirmed, window, cx)
                });
                match step {
                    Ok(Step::Run(events)) => break events,
                    Ok(Step::Reopen(again)) => database = again,
                    Ok(Step::Ask(answer)) => {
                        if !answer.await {
                            view.update(cx, |view, cx| view.cancel(cx)).ok();
                            return;
                        }
                        confirmed = true;
                        let Ok(again) = view.update(cx, |view, cx| view.database(cx)) else {
                            return;
                        };
                        database = again;
                    }
                    Ok(Step::Stop) | Err(_) => return,
                }
            };
            while let Ok(event) = events.recv().await {
                let finished = event == RunEvent::Finished;
                if view.update(cx, |view, cx| view.event(event, cx)).is_err() || finished {
                    return;
                }
            }
        });
        // The last run's, dropped, ends it.
        self.live = Some(Live {
            run: None,
            database: None,
            fetching: false,
            _task: task,
            ticker: Task::ready(()),
        });
        self.tick(cx);
        cx.notify();
    }

    /// Refuses to run `sql` on read-only `connection`, saying why of its
    /// statement `index`, in place of the run shown, which is let go.
    pub(crate) fn refuse(
        &mut self,
        connection: Connection,
        sql: String,
        index: usize,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.live = None;
        self.reset(connection, sql, State::Refused { index, message }, cx);
    }

    /// Shows `sql` of `connection` in `state`, with no results.
    fn reset(&mut self, connection: Connection, sql: String, state: State, cx: &mut Context<Self>) {
        self.statements = (fe_db::statements(&sql, Dialect::Sqlite).into_iter())
            .map(|statement| statement.range)
            .collect();
        self.sql = sql;
        self.connection = Some(connection);
        self.state = state;
        self.current = 0;
        self.sets.clear();
        self.changed = (0, 0);
        self.shown = 0;
        self.sort = None;
        self.show_set(0, cx);
    }

    /// Redraws once a second while running, so its time ticks.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let ticker = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let running = view.update(cx, |view, cx| {
                    cx.notify();
                    matches!(view.state, State::Running(_))
                });
                if !matches!(running, Ok(true)) {
                    return;
                }
            }
        });
        if let Some(live) = &mut self.live {
            live.ticker = ticker;
        }
    }

    /// The connection's database, being opened.
    fn database(&self, cx: &mut Context<Self>) -> Task<Option<Result<Arc<Database>, DbError>>> {
        let Some(connection) = &self.connection else {
            return Task::ready(None);
        };
        let id = connection.id.clone();
        databases_store::store(cx).update(cx, |store, cx| store.database(&id, cx))
    }

    /// The database is open, or failed to. The connection may have changed
    /// meanwhile, so it's asked again what it allows, and the run starts
    /// only then.
    fn opened(
        &mut self,
        database: Option<Result<Arc<Database>, DbError>>,
        confirmed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Step {
        if !matches!(self.state, State::Running(_)) {
            return Step::Stop;
        }
        let database = match database {
            Some(Ok(database)) => Some(database),
            Some(Err(error)) => {
                self.fail(0, error.to_string(), cx);
                return Step::Stop;
            }
            None => None,
        };
        let store = databases_store::store(cx);
        let connection = (self.connection.as_ref())
            .and_then(|shown| store.read(cx).connection(&shown.id).cloned());
        let Some((database, connection)) = database.zip(connection) else {
            let message = tr!("workbench-sql-results-connection-gone").to_string();
            self.fail(0, message, cx);
            return Step::Stop;
        };
        if !store.read(cx).is_current(&connection.id, &database) {
            return Step::Reopen(self.database(cx));
        }
        match sql_run::verdict(&connection, &self.sql) {
            Verdict::Refuse { index, message } => {
                let sql = std::mem::take(&mut self.sql);
                self.refuse(connection, sql, index, message, cx);
                return Step::Stop;
            }
            Verdict::Ask(lines) if !confirmed => {
                let answer = sql_run::ask(&connection.name, &lines, window, cx);
                return Step::Ask(Box::pin(answer));
            }
            Verdict::Run | Verdict::Confirmed | Verdict::Ask(_) => {}
        }
        let run = database.run(self.sql.clone(), Dialect::Sqlite);
        let events = run.events.clone();
        // Followed by the store too, as this view may be rerun or closed
        // before it hears what the run did.
        if (0..self.statements.len()).any(|index| self.changes_schema(index))
            && let Some(connection) = &self.connection
        {
            let id = connection.id.clone();
            let store = databases_store::store(cx);
            store.update(cx, |store, cx| store.refresh_after_run(id, &database, cx));
        }
        let Some(live) = self.live.as_mut() else {
            return Step::Stop;
        };
        live.run = Some(run);
        live.database = Some(Arc::downgrade(&database));
        Step::Run(events)
    }

    fn fail(&mut self, index: usize, message: String, cx: &mut Context<Self>) {
        self.state = State::Failed { index, message };
        cx.notify();
    }

    /// One of the run's events.
    fn event(&mut self, event: RunEvent, cx: &mut Context<Self>) {
        match event {
            RunEvent::StatementStarted { index, .. } => self.current = index,
            RunEvent::Columns(columns) => {
                self.sets.push(ResultSet {
                    index: self.current,
                    columns: columns.into(),
                    rows: Rc::default(),
                    more: false,
                    cut: false,
                    elapsed: Duration::ZERO,
                });
                if self.sets.len() == 1 {
                    self.show_set(0, cx);
                }
            }
            RunEvent::Rows(rows) => {
                let cap = self.row_cap;
                if let Some(set) = self.sets.last_mut() {
                    let mut loaded = set.rows.borrow_mut();
                    let room = cap.saturating_sub(loaded.len());
                    loaded.extend(rows.into_iter().take(room));
                }
                if self.shown + 1 == self.sets.len() {
                    self.rows_changed(cx);
                }
            }
            RunEvent::StatementDone {
                changed,
                elapsed,
                more,
            } => self.statement_done(changed, elapsed, more, cx),
            RunEvent::Error { index, error } => {
                self.transaction_changed(cx);
                // A run holding rows, ended by a later run on the
                // connection: what it shows stands, cut.
                let held = self.state == State::Done && error == DbError::Interrupted;
                self.end_run(held);
                match error {
                    _ if held => {}
                    DbError::Interrupted => self.state = State::Cancelled,
                    error => self.fail(index, error.to_string(), cx),
                }
            }
            RunEvent::Finished => {
                self.end_run(false);
                if matches!(self.state, State::Running(_)) {
                    self.state = State::Done;
                }
            }
        }
        cx.notify();
    }

    /// The run is over: no set has more rows to fetch, `cut` saying that
    /// one which had them is left short.
    fn end_run(&mut self, cut: bool) {
        if let Some(live) = &mut self.live {
            live.fetching = false;
            live.run = None;
        }
        for set in &mut self.sets {
            if std::mem::take(&mut set.more) {
                set.cut |= cut;
            }
        }
    }

    fn statement_done(
        &mut self,
        changed: Option<u64>,
        elapsed: Duration,
        more: bool,
        cx: &mut Context<Self>,
    ) {
        self.transaction_changed(cx);
        let last = self.statements.len().saturating_sub(1);
        let cap = self.row_cap;
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.fetching = false;
        if let Some(changed) = changed {
            self.changed.0 += 1;
            self.changed.1 += changed;
            if self.changes_schema(self.current) {
                self.refresh_schema(cx);
            }
            return;
        }
        let Some(set) = self.sets.last_mut() else {
            return;
        };
        set.elapsed = elapsed;
        set.more = more;
        if more && (set.index < last || set.rows.borrow().len() >= cap) {
            // Only the last statement keeps its cursor, and none past the
            // cap: let go of it, so the run goes on, or ends.
            set.more = false;
            set.cut = true;
            if let Some(run) = &live.run {
                run.next_statement();
            }
        } else if more {
            // Holding rows for the asking: nothing runs.
            self.state = State::Done;
        }
        cx.notify();
    }

    /// Whether the run's connection is in a transaction, as of its last
    /// statement, from whichever view: false before the run has started.
    pub(crate) fn in_transaction(&self) -> bool {
        (self.live.as_ref())
            .and_then(|live| live.database.as_ref()?.upgrade())
            .is_some_and(|database| database.in_transaction())
    }

    /// A statement ended, which may have begun or ended a transaction: the
    /// other views on the connection, whose badge says so, draw again.
    fn transaction_changed(&self, cx: &mut Context<Self>) {
        let Some(id) = self.connection.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        let this = cx.entity_id();
        let views: Vec<_> = (cx.try_global::<Views>().into_iter())
            .flat_map(|views| views.0.values().filter_map(WeakEntity::upgrade))
            .filter(|view| view.entity_id() != this)
            .collect();
        for view in views {
            view.update(cx, |view, cx| {
                if view.connection.as_ref().is_some_and(|c| c.id == id) {
                    cx.notify();
                }
            });
        }
    }

    /// Whether statement `index` may change what a schema read finds:
    /// `CREATE`, `ALTER`, `DROP` and the like, or the end of a transaction,
    /// which may have held one.
    fn changes_schema(&self, index: usize) -> bool {
        let statement = self.statement_text(index);
        match fe_db::effect(statement, Dialect::Sqlite) {
            Effect::Schema
            | Effect::Destructive(fe_db::Destructive::Drop | fe_db::Destructive::AlterDrop) => true,
            Effect::Transaction => {
                let verb = statement.split(|c: char| !c.is_ascii_alphabetic()).next();
                verb.is_some_and(|verb| {
                    ["COMMIT", "END", "ROLLBACK", "RELEASE"]
                        .iter()
                        .any(|end| verb.eq_ignore_ascii_case(end))
                })
            }
            _ => false,
        }
    }

    /// Reads the connection's schema again, as a statement just changed it,
    /// if it had been read. The store reads it on a database of its own, so
    /// a later statement holding rows doesn't hold the read up.
    fn refresh_schema(&self, cx: &mut Context<Self>) {
        let Some(connection) = &self.connection else {
            return;
        };
        let id = connection.id.clone();
        let store = databases_store::store(cx);
        store.update(cx, |store, cx| {
            if store.schema_state(&id) != databases_store::SchemaState::Unread {
                store.refresh(&id, cx);
            }
        });
    }

    /// Shows set `ix` in the grid, unsorted.
    fn show_set(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.shown = ix;
        self.sort = None;
        let model = match self.sets.get(ix) {
            Some(set) => ResultRows {
                columns: set.columns.clone(),
                rows: set.rows.clone(),
                order: None,
                name: self.title(),
            },
            None => ResultRows::default(),
        };
        self.table.update(cx, |table, cx| {
            table.set_sort(None, cx);
            table.set_model(model, cx);
        });
        cx.notify();
    }

    /// The shown set's rows grew: sorted again if they were.
    fn rows_changed(&mut self, cx: &mut Context<Self>) {
        let order = self.order();
        self.table.update(cx, |table, cx| {
            table.model_mut().order = order;
            table.model_changed(cx);
        });
    }

    /// The shown set's loaded rows in their sorted order, if sorted.
    fn order(&self) -> Option<Rc<[usize]>> {
        let (column, sort) = self.sort?;
        let set = self.sets.get(self.shown)?;
        let rows = set.rows.borrow();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        let value = |ix: usize| rows[ix].get(column).unwrap_or(&Value::Null);
        order.sort_by(|&a, &b| {
            let (x, y) = (value(a), value(b));
            // NULLs last either way.
            match (x, y) {
                (Value::Null, Value::Null) => Ordering::Equal,
                (Value::Null, _) => Ordering::Greater,
                (_, Value::Null) => Ordering::Less,
                _ => match sort {
                    SortState::Ascending => compare(x, y),
                    SortState::Descending => compare(y, x),
                },
            }
        });
        Some(order.into())
    }

    fn table_event(
        &mut self,
        _: &Entity<DataTable<ResultRows>>,
        event: &DataTableEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match *event {
            DataTableEvent::HeaderClicked(column) => self.cycle_sort(column, cx),
            DataTableEvent::NearEnd => self.fetch(cx),
            DataTableEvent::CellActivated { .. } | DataTableEvent::FocusMoved { .. } => {}
        }
    }

    /// Sorts the loaded rows by `column` ascending, then descending, then
    /// not.
    pub(crate) fn cycle_sort(&mut self, column: usize, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            Some((sorted, SortState::Ascending)) if sorted == column => {
                Some((column, SortState::Descending))
            }
            Some((sorted, SortState::Descending)) if sorted == column => None,
            _ => Some((column, SortState::Ascending)),
        };
        let sort = self.sort;
        self.table.update(cx, |table, cx| table.set_sort(sort, cx));
        self.rows_changed(cx);
        cx.notify();
    }

    /// The grid is near its end: the next page, if there's more and none
    /// is on its way.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        let cap = self.row_cap;
        let Some(set) = self.sets.get(self.shown) else {
            return;
        };
        if self.state != State::Done {
            return;
        }
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let loaded = set.rows.borrow().len();
        if !set.more || live.fetching || loaded >= cap {
            return;
        }
        if let Some(run) = &live.run {
            live.fetching = true;
            run.fetch(PAGE.min(cap - loaded));
            // Running again, to be cancelled, until the page comes.
            self.state = State::Running(Instant::now());
            self.tick(cx);
        }
        cx.notify();
    }

    /// `sql.cancel`: stops the statement running, if one is.
    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Running(_)) {
            return;
        }
        match self.live.as_mut().and_then(|live| live.run.take()) {
            // Dropping this view's run stops it, and only it: a later run on
            // the connection, from another view, is left alone. Its events
            // still come, ending in `Interrupted`.
            Some(run) => drop(run),
            // Still opening the database: the run never starts.
            None => {
                self.live = None;
                self.state = State::Cancelled;
            }
        }
        cx.notify();
    }

    fn title(&self) -> SharedString {
        tr!("workbench-sql-results-title", name = self.name.clone())
    }

    /// The statement the header names: the shown set's, the failed one, or
    /// the run's first; its first line, cut.
    pub(crate) fn first_line(&self) -> String {
        let index = match (&self.state, self.sets.get(self.shown)) {
            (State::Failed { index, .. } | State::Refused { index, .. }, _) => *index,
            (_, Some(set)) => set.index,
            _ => 0,
        };
        let statement = (self.statements.get(index))
            .and_then(|range| self.sql.get(range.clone()))
            .unwrap_or_default();
        cut(statement.lines().next().unwrap_or_default(), FIRST_LINE)
    }

    /// The header's state, as it reads.
    pub(crate) fn state_text(&self) -> SharedString {
        let set = self.sets.get(self.shown);
        let text = match &self.state {
            State::Running(since) => tr!(
                "workbench-sql-results-running",
                seconds = format!("{:.1}", since.elapsed().as_secs_f64())
            ),
            State::Cancelled => tr!("workbench-sql-results-cancelled"),
            State::Failed { index, message } if self.statements.len() > 1 => tr!(
                "workbench-sql-results-error-at",
                number = index + 1,
                message = message.clone()
            ),
            State::Failed { message, .. } | State::Refused { message, .. } => {
                message.clone().into()
            }
            State::Done => match set {
                Some(set) => {
                    let loaded = set.rows.borrow().len();
                    match set.more {
                        true => tr!("workbench-sql-results-rows-more", rows = grouped(loaded)),
                        false => tr!(
                            "workbench-sql-results-rows",
                            count = loaded,
                            rows = grouped(loaded),
                            time = duration(set.elapsed)
                        ),
                    }
                }
                None if self.changed.0 > 1 => self.summary(),
                None => tr!(
                    "workbench-sql-results-changed",
                    count = self.changed.1,
                    rows = grouped(self.changed.1 as usize)
                ),
            },
        };
        let sorted = set.is_some_and(|set| set.more) && self.sort.is_some();
        match sorted {
            true => tr!("workbench-sql-results-sorted-loaded", state = text),
            false => text,
        }
    }

    /// "2 statements changed 5 rows".
    fn summary(&self) -> SharedString {
        let (statements, rows) = self.changed;
        tr!(
            "workbench-sql-results-summary",
            statements = statements,
            count = rows,
            rows = grouped(rows as usize)
        )
    }

    /// The note under the header: the row cap reached, or a set cut short
    /// by a later statement.
    pub(crate) fn note(&self) -> Option<SharedString> {
        let set = self.sets.get(self.shown)?;
        let loaded = set.rows.borrow().len();
        match (set.cut, loaded >= self.row_cap) {
            (true, true) => Some(tr!(
                "workbench-sql-results-capped",
                rows = grouped(self.row_cap)
            )),
            (true, false) => Some(tr!("workbench-sql-results-cut", rows = grouped(loaded))),
            (false, _) => None,
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = &cx.theme().colors;
        let (muted, error) = (colors.text.muted, BadgeTone::Error.colors(colors).0);
        let tone = |tone: BadgeTone| tone.colors(colors).0;
        let badge = |text: SharedString, color: Hsla| {
            div()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(color)
                .text_color(color)
                .text_size(px(11.))
                .child(text)
        };
        let connection = self.connection.as_ref().map(|connection| {
            let badge = if connection.production {
                Some(badge(
                    tr!("workbench-databases-production"),
                    tone(BadgeTone::Warning),
                ))
            } else if connection.read_only {
                Some(badge(
                    tr!("workbench-databases-read-only"),
                    tone(BadgeTone::Neutral),
                ))
            } else {
                None
            };
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().child(connection.name.clone()))
                .children(badge)
        });
        let failed = self.failed();
        let production = self.connection.as_ref().is_some_and(|c| c.production);
        let running = matches!(self.state, State::Running(_));
        let this = cx.weak_entity();
        let cancel = running.then(|| {
            Button::new(
                verbatim!("sql-results-cancel"),
                text!("workbench-sql-results-cancel"),
            )
            .small()
            .on_click(move |_, _, cx| {
                this.update(cx, |view, cx| view.cancel(cx)).ok();
            })
        });
        let transaction = self.in_transaction().then(|| {
            badge(
                tr!("workbench-sql-results-in-transaction"),
                tone(BadgeTone::Warning),
            )
        });
        let summary = (self.changed.0 > 0 && !self.sets.is_empty()).then(|| {
            div()
                .debug_selector(|| verbatim!("sql-results-summary").into())
                .text_color(muted)
                .child(self.summary())
        });
        let segments = (self.sets.len() > 1).then(|| {
            let this = cx.weak_entity();
            SegmentedControl::new(
                verbatim!("sql-results-sets"),
                tr!("workbench-sql-results-sets"),
            )
            .small()
            .segments(
                (self.sets.iter())
                    .map(|set| segment(set.index + 1, self.statement_text(set.index))),
            )
            .selected(self.shown)
            .on_change(move |ix, _, cx| {
                let ix = *ix;
                this.update(cx, |view, cx| view.show_set(ix, cx)).ok();
            })
        });
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(colors.border.subtle)
            .when(production, |header| {
                header.bg(tone(BadgeTone::Warning).opacity(0.12))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(connection)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(muted)
                            .child(self.first_line()),
                    )
                    .children(transaction),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(|| verbatim!("sql-results-state").into())
                            .when(failed, |state| state.text_color(error))
                            .child(self.state_text()),
                    )
                    .children(cancel),
            )
            .children(summary)
            .children(segments)
            .children(self.note().map(|note| div().text_color(muted).child(note)))
    }

    /// Whether the header shows an error.
    pub(crate) fn failed(&self) -> bool {
        matches!(self.state, State::Failed { .. } | State::Refused { .. })
    }

    fn statement_text(&self, index: usize) -> &str {
        (self.statements.get(index))
            .and_then(|range| self.sql.get(range.clone()))
            .unwrap_or_default()
    }
}

impl Focusable for QueryResultsView {
    /// The grid's, so showing the tab focuses it.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
    }
}

impl Render for QueryResultsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = self.header(cx);
        let ui = fe_ui::ui_theme(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(ui.background)
            .text_color(ui.text)
            .text_size(px(13.))
            .child(header)
            .child(
                div()
                    .debug_selector(|| verbatim!("sql-results-grid").into())
                    .flex_1()
                    .min_h_0()
                    .child(self.table.clone()),
            )
    }
}

impl PaneItem for QueryResultsView {
    const KIND: &'static str = "fastedit.query_results";

    /// `Results: q.sql`, or `Results: users`.
    fn tab_title(&self, _: &App) -> SharedString {
        self.title()
    }

    fn window_title(&self, cx: &App) -> SharedString {
        format!("{} — {}", self.tab_title(cx), fe_config::APP_NAME).into()
    }

    /// The source's file, to tell views with the same title apart. The
    /// view keeps the default `None` [`PaneItem::path`].
    fn tab_path<'a>(&'a self, _: &'a App) -> Option<&'a Path> {
        self.path.as_deref()
    }
}

#[cfg(test)]
impl QueryResultsView {
    pub(crate) fn table(&self) -> &Entity<DataTable<ResultRows>> {
        &self.table
    }

    /// The shown set's column names.
    pub(crate) fn column_names(&self) -> Vec<String> {
        (self.sets.get(self.shown).into_iter())
            .flat_map(|set| set.columns.iter().map(|c| c.name.clone()))
            .collect()
    }

    /// The shown set's rows as the grid draws them, in order.
    pub(crate) fn shown_rows(&self, cx: &App) -> Vec<Vec<String>> {
        let model = self.table.read(cx).model();
        (0..model.row_count())
            .map(|row| {
                (0..model.column_count())
                    .map(|column| model.cell(row, column).text.to_string())
                    .collect()
            })
            .collect()
    }

    /// The segments' labels.
    pub(crate) fn segments(&self) -> Vec<String> {
        (self.sets.iter())
            .map(|set| segment(set.index + 1, self.statement_text(set.index)).to_string())
            .collect()
    }

    pub(crate) fn is_running(&self) -> bool {
        matches!(self.state, State::Running(_))
    }

    pub(crate) fn set_row_cap(&mut self, cap: usize) {
        self.row_cap = cap;
    }

    pub(crate) fn show(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.show_set(ix, cx);
    }
}
