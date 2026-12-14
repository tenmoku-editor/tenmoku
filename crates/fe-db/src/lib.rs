//! Database support's headless parts: the text logic that running SQL from
//! an editor needs, and connections that run it.
//!
//! [`statements`] splits SQL text into statements, [`statement_at`] finds the
//! one at a caret and [`statements_in`] the ones a selection runs. They scan
//! the text lexically (literals, comments, Postgres dollar quotes, SQLite
//! trigger bodies) rather than parse it, so they work on any `.sql` file with
//! no grammar installed and don't trip over dialect syntax.
//!
//! [`completion_context`] says what completing at a caret offers: table and
//! view names, a relation's columns, or the statement's columns.
//!
//! [`effect()`] says what a statement does ([`Effect`]: read, write, schema
//! change, destructive), for read-only connections and confirming risky
//! statements.
//!
//! [`Database`] is an open connection, so far to SQLite files only: runs of
//! statements with their rows paged out ([`Run`], [`RunEvent`]), cancel, and
//! the [`Schema`]. [`write_csv`], [`JsonWriter`] and [`tsv_line`] write results out. Its work happens on a worker thread of its own, never the
//! caller's. Connections are read-only by default and hardened against a
//! hostile file (`src/sqlite.rs` says how, and why).
//!
//! Nothing here draws anything.

mod connection;
mod context;
mod effect;
mod export;
mod schema;
mod sqlite;
mod statements;
mod value;

pub use connection::{
    Batch, Database, DbError, OpenOptions, PAGE, Run, RunAll, RunAllError, RunEvent,
};
pub use context::{CompletionContext, RelationRef, completion_context, identifier, relations};
pub use effect::{Destructive, Effect, effect, kind};
pub use export::{JsonWriter, tsv_line, write_csv, write_csv_header, write_json};
pub use schema::{ColumnInfo, Index, Schema, SchemaDb, Table};
pub use sqlite::BUSY_TIMEOUT;
pub use statements::{Dialect, Statement, statement_at, statements, statements_in};
pub use value::{Column, Row, Value};
