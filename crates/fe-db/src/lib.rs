//! Database support's headless parts. For now, two pieces of text logic that
//! running SQL from an editor needs.
//!
//! [`statements`] splits SQL text into statements, [`statement_at`] finds the
//! one at a caret and [`statements_in`] the ones a selection runs. They scan
//! the text lexically (literals, comments, Postgres dollar quotes, SQLite
//! trigger bodies) rather than parse it, so they work on any `.sql` file with
//! no grammar installed and don't trip over dialect syntax.
//!
//! [`effect()`] says what a statement does ([`Effect`]: read, write, schema
//! change, destructive), for read-only connections and confirming risky
//! statements.
//!
//! Nothing here connects to a database or draws anything.

mod effect;
mod statements;

pub use effect::{Destructive, Effect, effect};
pub use statements::{Dialect, Statement, statement_at, statements, statements_in};
