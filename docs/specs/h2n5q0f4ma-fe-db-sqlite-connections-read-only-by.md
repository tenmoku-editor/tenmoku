---
task_uid: "01m9cd4qfs0crbgph2n5q0f4ma"
task: "T2406"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-db tests pages_rows_and_fetches_more, runs_statements_in_order_and_reports_changes and the_first_error_ends_the_run pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-db test interrupt_cancels_a_long_statement passes: a recursive CTE is interrupted within 1 s and the connection then runs SELECT 1"
    required: true
    manual: false
  - id: "C3"
    text: "fe-db tests read_only_refuses_writes_and_never_creates, hardened_against_hostile_schema and transactions_are_reported pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-db tests lists_tables_views_columns_indexes_triggers, attached_databases_are_listed and quoted_identifiers pass"
    required: true
    manual: false
  - id: "C5"
    text: "cargo deny check passes with no new licence exception; the close-out records the release binary size before and after rusqlite"
    required: true
    manual: false
---

# fe-db: SQLite connections, read-only by default and hardened against hostile files, with paged results, cancel, transactions and the schema (tables, views, columns, indexes, triggers)

# fe-db: SQLite connections, read-only by default and hardened, with paged results, cancel and the schema

Card 2 of 10 of phase 1 (SQLite end to end) of the database feature (user
request 2026-12-09). This card gives `fe-db` its engine API: open a SQLite file,
run statements with rows paged out, cancel, and read the schema. Everything is
off the caller's thread. The UI cards (Databases panel, Run SQL, completion)
use only this API. It lands alone, with no UI.

## Why in process, on a worker thread per connection

The design doc's §2 says why databases are built in and not a plugin. Plugins
have no TCP, no table surface, and a 100 ms call deadline. This card keeps the
API message-passing (requests in, events out on a channel), so the engine
could later move behind a sidecar process without UI changes.

## Dependency

`rusqlite` with the `bundled` feature goes in the workspace `[workspace.dependencies]`
in the root `Cargo.toml`, with a comment in the style of the others: what it
is, its licence, and why bundled. rusqlite and libsqlite3-sys are MIT, and
SQLite itself is public domain. Bundled pins one SQLite on every OS, with
defensive config and the same behaviour everywhere.

`cargo deny check` must pass with no new exception. Nothing is copied into the
repo, so `THIRD_PARTY.md` doesn't change. Don't enable `load_extension`.

In the close-out, record the release binary's size before and after, from
`cargo build -p fastedit --release` on any one OS.

## What to build

### `src/value.rs`

- `pub enum Value { Null, Integer(i64), Real(f64), Text(String), Blob(Vec<u8>) }`
- `pub struct Column { name: String, decl_type: Option<String> }`
- `pub type Row = Vec<Value>`

### `src/connection.rs` (engine-neutral)

```rust
pub struct OpenOptions { pub read_only: bool }

pub struct Database { /* a handle to the worker */ }

impl Database {
    pub fn open_sqlite(path: &Path, options: OpenOptions) -> Result<Database, DbError>;
    /// Starts a run. A run already going is interrupted first.
    pub fn run(&self, sql: String, dialect: Dialect) -> Run;
    pub fn schema(&self) -> impl Future<Output = Result<Schema, DbError>>;
    /// Thread-safe.
    pub fn interrupt(&self);
    pub fn in_transaction(&self) -> bool;
}

pub struct Run {
    pub events: async_channel::Receiver<RunEvent>,
    /* … */
}

impl Run {
    /// Asks for up to `rows` more of the current result set.
    pub fn fetch(&self, rows: usize);
}

pub enum RunEvent {
    StatementStarted { index: usize, range: Range<usize> },
    Columns(Vec<Column>),
    Rows(Vec<Row>),
    StatementDone { changed: Option<u64>, elapsed: Duration, more: bool },
    Error { index: usize, error: DbError },
    Finished,
}

pub enum DbError {
    Open(String),
    Engine { code: i32, message: String },
    Interrupted,
    ReadOnly,
    Closed,
}
```

`DbError`'s strings are the engine's, verbatim. fe-db has no l10n catalogue.
The UI words its own messages.

- **Running.** `run` splits `sql` with `statements` from `statements.rs`
  (card 1) and runs each in turn. A statement that returns rows sends
  `Columns`, then a first page of `PAGE = 500` rows. It then holds its cursor
  until `fetch`, a new `run`, `interrupt` or drop. `StatementDone.more` says
  whether rows remain.
  - A statement that returns no rows reports `changed` (`sqlite3_changes`).
  - The first error ends the run (`Error`, then `Finished`).
  - A later statement waits until the previous one's rows are exhausted or it
    is moved past: when the caller asks for the next result set, or drops the
    rest. Give `Run` `next_statement()` for that.
- **The worker.** One thread per `Database` owns the `rusqlite::Connection` and
  any open statement. Requests come on a channel. Named with
  `verbatim!("fe-db sqlite")`, because a thread-name literal fails the l10n
  test (T1710).
- **Cancel.** `interrupt` uses rusqlite's `InterruptHandle`
  (`Connection::get_interrupt_handle`), so it works while the worker is busy.
  The statement ends with `Error { error: Interrupted }`.
- **Read-only.** `read_only: true` opens with `SQLITE_OPEN_READ_ONLY`, so
  SQLite itself refuses writes; such a refusal maps to `DbError::ReadOnly`.
  `read_only: false` opens read-write and never creates a missing file
  (`SQLITE_OPEN_READ_WRITE` without `CREATE`).
- **Hardening, on every connection:**
  - `SQLITE_DBCONFIG_DEFENSIVE` on, and `SQLITE_DBCONFIG_TRUSTED_SCHEMA` off;
  - no extension loading;
  - `busy_timeout` of 2 s, so a file another process is writing waits briefly
    and then errors rather than hanging.

  The module doc says why: a `.db` from a cloned repo is untrusted input.
- **Transactions.** `in_transaction()` is `!is_autocommit()`, read after each
  statement, so the UI can show a badge.

### `src/schema.rs`

```rust
pub struct Schema { pub databases: Vec<SchemaDb> }
pub struct SchemaDb { pub name: String, pub tables: Vec<Table>, pub views: Vec<Table> }
pub struct Table {
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<Index>,
    pub triggers: Vec<String>,
}
pub struct ColumnInfo {
    pub name: String,
    pub decl_type: String,
    pub not_null: bool,
    pub default: Option<String>,
    pub primary_key: u32,
    pub hidden: bool,
}
pub struct Index { pub name: String, pub unique: bool, pub columns: Vec<String> }
```

`SchemaDb.name` is `main`, `temp` or an attached database's name.

The schema is read on the worker:

- `PRAGMA database_list`;
- per database, `SELECT type, name FROM "<db>".sqlite_schema`, skipping
  `sqlite_%` internals;
- `pragma_table_xinfo`, `pragma_index_list` and `pragma_index_xinfo`, with
  every identifier quoted.

It is queued behind any running statement, never interleaved with its cursor.

## Files

- Root `Cargo.toml` (the workspace dependency)
- `Cargo.lock`
- `crates/fe-db/Cargo.toml`
- `crates/fe-db/src/lib.rs`
- `crates/fe-db/src/value.rs`
- `crates/fe-db/src/connection.rs`
- `crates/fe-db/src/sqlite.rs` (the worker)
- `crates/fe-db/src/schema.rs`
- New tests: `crates/fe-db/tests/sqlite_run.rs`, `crates/fe-db/tests/sqlite_schema.rs`

## Precedent

- New workspace dependency with a C build: fe-grammar-csv (f2232e918, T1300)
  touched `Cargo.toml`, `Cargo.lock` and the crate.
- Worker thread with an event channel the caller polls:
  `crates/fe-workbench/src/notebook_kernel.rs` (`Kernel`, `KernelEvent`). Use
  its shape. Don't import it; it is fe-workbench's.

## Reuse

- `async_channel` is already a workspace dependency (root `Cargo.toml`
  `async-channel = "2"`).
- `statements` and `Dialect` come from card 1.

## Tests (new files; temp files via `tempfile`, as the crate's dev-dependency if not already one)

`crates/fe-db/tests/sqlite_run.rs`:

- `pages_rows_and_fetches_more`: a table of 1,234 rows; `SELECT *` sends
  `Columns`, then 500 rows with `more: true`. `fetch(500)` twice brings the rest
  with `more: false`.
- `runs_statements_in_order_and_reports_changes`: `CREATE`; `INSERT` ×3;
  `SELECT` gives `changed` counts, then rows.
- `the_first_error_ends_the_run`: the second of three statements fails with
  the engine's message, and the third doesn't run.
- `interrupt_cancels_a_long_statement`: a recursive CTE counting to 10⁹ is
  interrupted from the test thread within 1 s with `Interrupted`. The
  connection then runs `SELECT 1`.
- `read_only_refuses_writes_and_never_creates`: a `read_only` open; an
  `INSERT` gives `DbError::ReadOnly` and the file's bytes are unchanged.
  Opening a missing path either way is `Open`, and no file appears.
- `hardened_against_hostile_schema`: a database whose view calls a non-
  innocuous function (`CREATE VIEW v AS SELECT load_extension('x')`, made with
  trusted schema on) fails `SELECT * FROM v`. `PRAGMA trusted_schema` reads 0.
- `transactions_are_reported`: after `BEGIN`, `in_transaction()` is true; after
  `COMMIT` it is false.

`crates/fe-db/tests/sqlite_schema.rs`:

- `lists_tables_views_columns_indexes_triggers`: a fixture with a table (a
  composite PK, a NOT NULL column with a default), a unique index, a view and a
  trigger is read back exactly.
- `attached_databases_are_listed`: `ATTACH` a second file; the schema has
  `main` and its name.
- `quoted_identifiers`: a table named `odd "name"; drop` reads back.

## Implementation notes

Reused: `statements` and `Dialect` (card 1) split each run; `async-channel`
(workspace) carries run events and the schema reply; `kiln_l10n::verbatim!`
names the thread and marks the fixed SQL; the worker's shape (requests in,
events out on a channel the caller polls) follows fe-workbench's
`notebook_kernel.rs` `Kernel`/`KernelEvent`, without importing it. Tests use
`tempfile` and `futures::executor::block_on` (both workspace) as
dev-dependencies, and rusqlite itself to build fixtures. rusqlite's `hooks`
feature (progress handler) was added in review round 1; it adds no crates. The two test files share
`tests/support/mod.rs` (review r1 F6, scope added in rev 2): fixture files,
`open`, a deadline `poll`, `next`, `to_end` and `rows`.

Dependency: `rusqlite = { version = "0.44", features = ["bundled",
"column_decltype"] }` (SQLite 3.55.0). `cargo deny check`: advisories, bans,
licences and sources ok, no new exception. The lock adds rusqlite,
libsqlite3-sys, hashlink, fallible-iterator, fallible-streaming-iterator,
vcpkg, and the wasm32-only sqlite-wasm-rs and rsqlite-vfs (not built on our
targets). Cargo also re-resolved cssparser-macros and gix-imara-diff to newer
syn/hashbrown while adding them; those two hunks were reverted so the lock only
adds, and `cargo metadata --locked` resolves.

Release binary size (`cargo build -p fastedit --release`, macOS arm64, the
`tenmoku` binary): 115,575,136 bytes before. fastedit doesn't depend on fe-db
yet, so this card as committed leaves the binary unchanged. To measure the
cost the UI cards will bring, a throwaway probe (not committed) made fastedit
depend on fe-db and call `open_sqlite`, `run`, `fetch`, `next_statement`,
`interrupt`, `schema` and `in_transaction`: 117,489,232 bytes, +1,914,096
(+1.8 MiB, +1.7%).

Review round 1 regression tests, beyond the spec's: in `sqlite_run.rs`
`next_statement_reports_a_write_failing_at_its_end` (F1),
`interrupt_before_the_first_step_isnt_lost` (F2: interrupts at 40 delays
after a run starts), `dropping_a_busy_run_stops_it` (F3, and a dropped older
run leaves its replacement alone), `dropping_the_database_stops_its_worker`,
and `transactions_are_reported` now reads the state at each statement's own
event, including an `OR ROLLBACK` rollback (F5); in `sqlite_schema.rs`
`tables_named_like_pragmas_dont_shadow_them` (F4). Against the round-0
worker the F1 and F3 tests fail (the dropped CTE ran 8.5 minutes); the F2
and F5 ones are races that rarely lose there, so they guard rather than
reproduce.

Review round 2 (F7–F10), each with a regression that fails against the
round-1 code and passes now:

- F7: a write holding rows (`INSERT … RETURNING` past its first page) has
  made all its changes, and letting go of its cursor resets it, which
  commits them. Ending it (interrupt, a new run, dropping the `Run`, losing
  its events, dropping the `Database`) now calls `sqlite3_interrupt` on the
  worker and steps once more: `sqlite3VdbeExec` checks the flag as a step
  begins, and a running statement keeps it, so the step fails with
  `SQLITE_INTERRUPT`, and SQLite rolls back an interrupted write's
  transaction (`sqlite3VdbeHalt`'s special errors), explicit ones too, as
  any interrupt of a write does. A read is still just dropped.
  `ending_a_paused_write_rolls_it_back` covers all four ways and checks the
  statement after it didn't run.
- F8: `Columns` (and the row width) is read after the first step, through
  the stepped row's statement, since a step can prepare the statement again
  for a schema another connection changed. So `Columns` comes once the first
  step has run, and a statement that fails at that step sends only its
  `Error`. The C2 test no longer waits for `Columns` before interrupting the
  count (whose first step never finishes), and the hardening test's direct
  `load_extension` call is `Error` right after `StatementStarted`.
  `columns_are_read_after_a_schema_change`: the connection's cached schema
  goes stale by another connection's `ALTER TABLE … ADD COLUMN`.
- F9: a trigger is matched to its table ignoring ASCII case, as SQLite
  compares names (`ON fOO` for `Foo`). A TEMP trigger, kept in
  `temp.sqlite_schema`, goes to the table in the database its `ON` clause
  names (`ON aux.t`, found with the crate's own `statements::Lexer`), or
  else the first of TEMP, `main` and the attached databases in order that
  has the name, as SQLite resolves an unqualified name. Each table's
  triggers stay sorted by name. `triggers_find_their_tables_as_sqlite_does`.
- F10: `sqlite3_interrupt` is only called while the worker is on the run
  being cancelled, checked under the lock the worker takes to set and clear
  its active run, so cancelling a run that's over or still queued can't stop
  a schema read or another run. A queued run's flag still cancels it when
  it comes up. `interrupts_leave_a_schema_read_alone`: 300 tables read while
  another thread interrupts, with a run queued behind.

Decisions the spec left open:

- `changed` for a statement that returns no rows is `sqlite3_changes` only
  when `sqlite3_total_changes` moved during it, else 0: `sqlite3_changes`
  keeps the last DML's count through DDL, so `CREATE` after an `INSERT` would
  otherwise report the insert's rows. A statement that returns rows reports
  `None`.
- `StatementDone` comes after every page, `more` saying whether rows remain;
  `more` is exact, as the worker reads one row ahead. `elapsed` is the
  engine's time on the statement so far, excluding waits for `fetch`.
- Cancel is run-scoped: each `Run` has a cancel flag. `Database::interrupt`
  (and a new `run`, and dropping the `Database`) sets the latest run's flag,
  calls the `InterruptHandle` and sends a `Cancel { id }` request that wakes
  a worker holding that run's cursor. Dropping a `Run` sets only its own
  flag and sends its own `Cancel`, so it never touches a later run. The
  worker checks the flag between statements, and a progress handler
  (rusqlite's `hooks` feature, every 1,000 VM instructions) checks it while
  a statement executes: `sqlite3_interrupt` alone is lost when it lands
  before a statement's first step, since SQLite clears the flag as a
  statement starts with none active (review r1 F2), and a dropped `Run`
  never called it (F3).
- Transaction state is published before each `StatementDone` and `Error` is
  sent, and for an error only after the failed statement is dropped, so a
  caller reacting to the event reads the state as of it (r1 F5).
- `next_statement()` on a statement that writes (`!sqlite3_stmt_readonly`,
  as `INSERT … RETURNING`) runs it to its end, unsent, before going on, so an
  error it ends with (a deferred foreign key) ends the run instead of being
  rolled back unseen (r1 F1). A read is just dropped.
- A schema read asked for while a run holds a cursor waits until the run is
  over, as the spec says; a run whose rows are never fetched or dropped so
  holds it.
- Dropping the `Database` sends the worker a close, so it ends (and closes
  the connection) even when a `Run` outlives it.
- `open_sqlite` reads `PRAGMA schema_version`, so a file that isn't a
  database is an `Open` error, not one on the first statement. No
  `SQLITE_OPEN_URI`, so a path is never parsed as a URI.
- `load_extension` stays off without a `SQLITE_DBCONFIG_ENABLE_LOAD_EXTENSION`
  call: rusqlite doesn't expose it without its `load_extension` feature, and
  off is SQLite's default. The hardening test checks a direct
  `SELECT load_extension('x')` is refused ("not authorized") as well as the
  view.
- rusqlite's column-name and decl-type accessors panic on bytes that aren't
  UTF-8, which a crafted file can hold; result columns are read under
  `catch_unwind`, and such a name reads as U+FFFD. Schema names are read as
  values, lossily, never through those accessors.
- Schema: read with PRAGMA statements (`PRAGMA database_list`,
  `PRAGMA "<db>".table_xinfo('<table>')`, `index_list`, `index_xinfo`), the
  database name a quoted identifier and the table or index name a quoted
  string literal. Not the `pragma_…` table-valued functions, which a table
  of that name in the file shadows (r1 F4). Indexes
  a `PRIMARY KEY` made (origin `pk`) are left out, since `primary_key` on the
  columns says it; `UNIQUE`-constraint autoindexes stay. `hidden` is true for
  a virtual table's hidden column only (xinfo `hidden = 1`), not a generated
  column. An expression column of an index is an empty string. A table's or
  view's columns that can't be read (a hostile view, an unknown virtual-table
  module) are empty rather than failing the whole schema.
