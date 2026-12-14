---
task_uid: "01m9cd5ht10dj7r31sdz2xaab5"
task: "T2414"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-db tests relations_after_from_and_join, aliases_resolve, columns_in_where_know_the_statements_tables, nothing_in_strings_or_comments, insert_into_column_list and quoted_and_schema_qualified_names pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests sql_completion::sql_completion_tests::from_offers_tables_and_views, ::alias_dot_offers_that_tables_columns and ::ambiguous_columns_are_qualified pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests sql_completion::sql_completion_tests::no_connection_no_items and ::a_new_table_is_offered_after_create pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench ignore_assist_tests and extension_snippets_tests pass unchanged"
    required: true
    manual: false
---

# Schema-aware SQL completion: tables and views after FROM/JOIN, the statement's columns (aliases resolved, ambiguous ones qualified) and alias-dot columns, from the file's connection

# Schema-aware completion in .sql files: table and view names after FROM and JOIN, the statement's columns, and alias-dot columns, from the file's connection

Card 10 of 10 of phase 1 of the database feature (user request 2026-12-09:
"schema-aware completion in .sql files"). In a `.sql` file bound to a
connection (card 6), the completion menu offers the connection's tables, views
and columns, depending on where the caret is. It reads the schema the
Databases panel already caches (card 4), so it never queries the database while
typing.

## Why our own, not a SQL language server

None is built in (`crates/fe-lsp/src/registry.rs`).

- **sqls** (MIT, Go) completes from the schema only by opening its own
  connection from a DSN in its config. That means a password in a file, and a
  second connection outside our read-only and production policy.
- **sqruff** (Apache-2.0) knows no schema.

The host already merges built-in completions beside the servers'
(`ignore_assist`), so this follows that.

## What to build

### `crates/fe-db/src/context.rs` (headless, lexical, reusing card 1's scanner)

```rust
pub fn completion_context(statement: &str, offset: usize, dialect: Dialect) -> CompletionContext;

pub enum CompletionContext {
    /// after FROM, JOIN, INTO, UPDATE, TABLE, or a FROM list's `,`
    Relations { prefix: Range<usize> },
    /// after `x.`
    ColumnsOf { qualifier: String, prefix: Range<usize> },
    /// SELECT list, WHERE, ON, SET, GROUP/ORDER BY, HAVING, a column list
    Columns { relations: Vec<RelationRef>, prefix: Range<usize> },
    None,
}

pub struct RelationRef {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
}
```

- `relations` comes from the statement's FROM and JOIN clauses, and from
  UPDATE's and INSERT INTO's table: `users u`, `users AS u`, quoted names, and
  `main.users`.
- The scanner ignores literals and comments: nothing is offered inside a string
  or a comment.

### `crates/fe-workbench/src/sql_completion.rs`

`sql_completions(workbench, cx, buffer, version, offset) -> Option<CompletionList>`
is called from `LspHover::completions` (`lsp.rs:3254`) as `ignore_assist`'s
path completions are, for buffers with the `sql` gate (card 6) and a bound
connection whose schema is cached. With no cache, it asks the store to load the
schema and offers nothing this time (`is_incomplete: true`).

- **Relations:** each table (kind Class) and view (kind Interface), with detail
  `table · 5 columns`, and the column list as documentation. Names needing
  quotes are inserted quoted. A non-`main` schema's names are offered as
  `schema.name`.
- **ColumnsOf(q):** the columns of the relation whose alias or name is `q`
  (kind Field, detail `INTEGER PK`).
- **Columns:** the columns of every relation in the statement. A name
  ambiguous across two relations is offered qualified (`u.id`, `o.id`). Then
  the relations themselves.
- **Trigger character:** `.` is added in `trigger_characters` (`lsp.rs:3241`)
  for gated buffers.
- Items come after any language server's, and the snippet merge is unchanged.
- **The cache stays fresh:** card 6 refreshes the schema after a `Schema`
  statement, and Refresh in the panel does too.

## Files

- `crates/fe-db/src/context.rs`
- `crates/fe-db/src/lib.rs`
- `crates/fe-db/tests/context.rs`
- `crates/fe-workbench/src/sql_completion.rs`
- `crates/fe-workbench/src/sql_completion_tests.rs`
- `crates/fe-workbench/src/lsp.rs`
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-workbench/src/databases_store.rs`

## Precedent

Complete paths in ignore files (2cf96c90e, T438): a new `ignore_assist.rs`
with its `_tests.rs`, merged in `lsp.rs` (`LspHover::completions` and
`trigger_characters`), plus `lib.rs`.

## Reuse

- The `LspHover` merge (`lsp.rs:3241-3310`): add one more host source beside
  `ignore_assist::path_completions`. Don't add a new provider or an
  `ExternalSource`, which is for plugins and needs an LSP manager.
- fe-db's scanner from card 1.
- The store's cached `Schema` from card 4.
- `ignore_assist_tests.rs`'s `offered` helper shape, for the tests. Share it if
  it can be lifted without scope creep; otherwise note the copy in
  Implementation notes.

## Tests

`crates/fe-db/tests/context.rs`:

- `relations_after_from_and_join`;
- `aliases_resolve`: in `SELECT u.| FROM users u JOIN orders o ON …` the caret
  is `ColumnsOf("u")`;
- `columns_in_where_know_the_statements_tables`;
- `nothing_in_strings_or_comments`;
- `insert_into_column_list`;
- `quoted_and_schema_qualified_names`.

`crates/fe-workbench/src/sql_completion_tests.rs` (declared from
`sql_completion.rs`):

- `from_offers_tables_and_views`;
- `alias_dot_offers_that_tables_columns`;
- `ambiguous_columns_are_qualified`;
- `no_connection_no_items`: an unbound `.sql` offers nothing and does no I/O;
- `a_new_table_is_offered_after_create`: run `CREATE TABLE t2(x)`, then `FROM `
  offers `t2`;
- `other_languages_unchanged`: `ignore_assist_tests` and
  `extension_snippets_tests` pass unchanged.

## Implementation notes

- **Reused:** fe-db's `Lexer`/`Token` (`statements.rs`) for the context scan
  and for `relations`; `statement_at` to find the caret's statement; the
  store's cached `Schema` (`DatabasesStore::schema`, its `dead_code` allow
  dropped) and `load`; `Workbench::is_sql_editor`, `sql_connection` and
  `is_remote`; the `LspHover` merge, beside `ignore_assist`; the existing
  `refresh_after_run` (card 6) for the after-`CREATE` freshness, untouched;
  `fe_lsp::kind_label` for the class/interface/field kinds.
- **API beyond the spec's enum:** fe-db also exports `relations(statement,
  dialect)`, which `ColumnsOf` needs to resolve its qualifier, and
  `identifier(name)`, a name quoted only when it must be.
  `RelationRef::is_aliased` compares aliases as SQLite does.
- **Scope addition (respec r2):** `l10n/en-US/databases.ftl` gains
  `workbench-sql-completion-table`/`-view` for the `table · 5 columns` detail.
- **Copies to share in a follow-up** (the shared homes are out of scope):
  - The test helpers `answer`, `place_caret` and the `offered` shape are
    copied from `crates/fe-workbench/src/ignore_assist_tests.rs:67-101` into
    `sql_completion_tests.rs`; `make_db` repeats
    `crates/fe-workbench/src/tests/databases_panel.rs:31` (`sql`). A shared
    home would be `crates/fe-workbench/src/tests/lsp.rs` / a `tests` support
    module.
  - Finding the editor showing a buffer at a version, and the
    "untouched before `offset`" check, is now in three places:
    `extension_snippets.rs:476-492`, `ignore_assist.rs:242-258,555-558` and
    `sql_completion.rs` (`sql_completions`).
  - Identifier quoting: `fe_db::identifier` could replace
    `crates/fe-db/src/sqlite.rs:677` (`quoted`, always quotes) and
    `crates/fe-workbench/src/sql_run.rs:243` (`select_all`'s closure).
