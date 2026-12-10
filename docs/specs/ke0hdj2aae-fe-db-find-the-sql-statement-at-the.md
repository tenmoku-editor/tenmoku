---
task_uid: "01m9cddbwmmmwhaqke0hdj2aae"
task: "T465"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-db tests splits_at_semicolons_outside_literals_and_comments, a_trigger_body_is_one_statement and postgres_dollar_quotes_and_nested_comments pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-db tests statement_at_finds_the_caret_statement, a_selection_runs_its_statements and comment_only_statements_are_dropped pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-db tests reads_writes_and_schema, destructive_statements (DELETE/UPDATE without a top-level WHERE, a subquery's WHERE not counting), with_heads_its_statement, leading_comments_and_case and unknown_is_not_read_only pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-db has no GPUI dependency (the gate's no_gpui stage passes) and cargo clippy -p fe-db --all-targets is clean"
    required: true
    manual: false
---

# fe-db: find the SQL statement at the caret or in a selection (quotes, comments, trigger bodies, dollar quotes) and classify what it does (read, write, schema, destructive) (Mac T2405)

# fe-db: find the statement at the caret, and say what a statement does

User request (2026-12-09): "What about a whole database plugin?" This is card 1
of 10 in phase 1, which is SQLite end to end; the full plan is in the feature's
design doc. This card starts the headless crate `fe-db` with two pieces of pure
text logic that every later card needs. One splits SQL text into statements and
finds the statement at a caret. The other classifies what a statement does
(read, write, schema change, or destructive), which the read-only and production
rules use. Nothing calls it yet, so it lands alone with no visible change.

## Why lexical, not the tree-sitter grammar

The SQL grammar (`extensions/grammars/sql`, `tree-sitter-sequel` 0.3.11) is an
optional download (pack `data`). It also misparses dialect-specific syntax, and
a statement must still be found in a `.sql` file without it. So this card uses a
small scanner that needs no dependency.

## What to build

A new crate, `crates/fe-db`. The workspace takes `crates/*`, so no root
`Cargo.toml` change is needed, though `Cargo.lock` gains the crate. It must
never depend on GPUI, which the gate's `no_gpui` stage checks. It holds no UI
strings.

### `src/statements.rs`

- `pub enum Dialect { Sqlite, Postgres, Mysql }`. Phase 1 uses `Sqlite`; the
  other two are here so the scanner's rules sit in one place.
- `pub fn statements(text: &str, dialect: Dialect) -> Vec<Statement>`. Here
  `Statement { range: Range<usize> }` runs from the statement's first
  non-space, non-comment byte through its terminating `;`, or to the text's end
  for the last statement. A statement holding only whitespace and comments is
  dropped.
- What the scanner knows:
  - a `;` outside a literal or comment ends a statement;
  - literals: `'…'` with `''`, `"…"` with `""`, `` `…` `` (MySQL and SQLite),
    `[…]` (SQLite);
  - comments: `-- …` to end of line, and `/* … */`, which nests in Postgres
    only;
  - Postgres `$tag$…$tag$`;
  - a SQLite `CREATE [TEMP|TEMPORARY] TRIGGER … BEGIN … END;` is one
    statement. Track BEGIN/END depth, counting `CASE … END`, inside a
    trigger's body.

  Keywords are matched case-insensitively, as whole words.
- `pub fn statement_at(text: &str, offset: usize, dialect: Dialect) -> Option<Statement>`:
  - the statement whose range contains `offset`;
  - else the one whose `;` is earlier on the same line, with only whitespace
    or a comment between it and `offset` (a caret just past `;`);
  - else `None`.
- `pub fn statements_in(text: &str, range: Range<usize>, dialect: Dialect) -> Vec<Statement>`:
  the statements a selection overlaps, each cut to the selection. A selection
  inside one statement gives that part alone, as DataGrip runs a selection.

### `src/effect.rs`

`pub fn effect(statement: &str, dialect: Dialect) -> Effect`:

```rust
pub enum Effect {
    Read,
    Write,
    Schema,
    Destructive(Destructive),
    Transaction,
    Unknown,
}

pub enum Destructive {
    Drop,
    Truncate,
    AlterDrop,
    DeleteWithoutWhere,
    UpdateWithoutWhere,
}
```

It reads the first keyword after comments.

- `SELECT`, `VALUES`, `EXPLAIN` and `SHOW` are `Read`.
- A leading `WITH … AS (…)` is skipped (parentheses balanced) to the statement
  it heads, so `WITH x AS (…) DELETE FROM t` is a delete.
- `PRAGMA name` and `PRAGMA name(arg)` are `Read`. `PRAGMA name = v` is `Write`.
- `INSERT`, `REPLACE`, `UPSERT` forms and `VACUUM` are `Write`.
- `UPDATE` and `DELETE` are `Write`, or `Destructive` when they have no
  top-level `WHERE`. A `WHERE` inside parentheses, such as a subquery's, isn't
  top level.
- `CREATE`, `ALTER` (except `ALTER … DROP`), `ATTACH` and `DETACH` are `Schema`.
- `DROP` is `Destructive(Drop)`, `TRUNCATE` is `Destructive(Truncate)`, and
  `ALTER TABLE … DROP` is `Destructive(AlterDrop)`.
- `BEGIN`, `COMMIT`, `ROLLBACK`, `SAVEPOINT`, `RELEASE` and `END` are
  `Transaction`.
- Anything else is `Unknown`. Callers treat `Unknown` as a write; the effect
  doc comment says so.

`Effect::is_read_only()` is true for `Read` and `Transaction` only.

## Files

- `crates/fe-db/Cargo.toml`
- `crates/fe-db/src/lib.rs`
- `crates/fe-db/src/statements.rs`
- `crates/fe-db/src/effect.rs`
- `crates/fe-db/tests/statements.rs`
- `crates/fe-db/tests/effect.rs`
- `Cargo.lock`

## Precedent

The new headless crate follows fe-runlog (335042663, T606): `Cargo.toml`,
`src/lib.rs` with module docs, one module per concern, and tests under `tests/`.

## Reuse

Nothing in the repo splits SQL. `rg -i "split.*statement|statement_at"` finds
nothing outside fe-vim. Don't use the tree-sitter grammar; see above.

## Tests (new files)

`crates/fe-db/tests/statements.rs`:

- `splits_at_semicolons_outside_literals_and_comments`: a `;` inside `'a;b'`,
  `"x;y"`, `` `q;r` ``, `[s;t]`, `-- c;` and `/* d; */` doesn't split. Three
  statements give three ranges whose texts are as written.
- `a_trigger_body_is_one_statement`: `CREATE TRIGGER t AFTER INSERT ON a BEGIN
  UPDATE b SET n = CASE WHEN 1 THEN 2 END; INSERT INTO c VALUES (1); END;
  SELECT 1;` gives 2 statements.
- `postgres_dollar_quotes_and_nested_comments`: a `$fn$ … ; … $fn$` body and
  `/* a /* b; */ c; */` don't split under `Postgres`. Under `Sqlite`, comments
  don't nest.
- `statement_at_finds_the_caret_statement`: carets inside each statement, just
  after its `;` on the same line, and on a blank line between two statements
  (`None`).
- `a_selection_runs_its_statements`: a selection over two and a half statements
  gives three, the last cut to the selection.
- `comment_only_statements_are_dropped`.

`crates/fe-db/tests/effect.rs`:

- `reads_writes_and_schema`: SELECT, EXPLAIN, PRAGMA x and PRAGMA x(y) are
  Read; PRAGMA x = 1, INSERT and VACUUM are Write; CREATE and ATTACH are
  Schema.
- `destructive_statements`:
  - DROP TABLE, TRUNCATE and ALTER TABLE t DROP COLUMN c are destructive;
  - `DELETE FROM t` and `UPDATE t SET a = 1` are destructive;
  - `DELETE FROM t WHERE id = 1` is Write;
  - `DELETE FROM t WHERE id IN (SELECT id FROM u WHERE x)` is Write;
  - `UPDATE t SET a = (SELECT b FROM u WHERE c)` is destructive, because its
    only WHERE is in the subquery.
- `with_heads_its_statement`: `WITH x AS (SELECT 1) DELETE FROM t` is
  destructive; `WITH x AS (SELECT 1) SELECT * FROM x` is Read.
- `leading_comments_and_case`: `-- note\n/* x */ select 1` is Read.
- `unknown_is_not_read_only`.

## Implementation notes

- Reused: nothing to reuse. The crate follows fe-runlog's layout. It has no
  dependencies. One `Lexer` in `statements.rs` (crate-private) serves both
  the splitter and `effect`, so the literal and comment rules sit in one place.
- Beyond the spec's lexical rules, for MySQL: `#` comments, `--` as a comment
  only before whitespace, and backslash escapes in `'…'` and `"…"`. For
  Postgres: `E'…'` strings with backslash escapes. Without these, a `;` in
  such a literal would split a statement.
- `statements_in` trims whitespace at a cut part's ends and drops a part left
  empty, so a selection reaching into the gap between two statements doesn't
  give an empty statement.
- `effect` goes further than the spec where a "read" keyword can change data,
  because the read-only rule relies on it. Each case has a test in
  `statements_that_run_or_write_under_a_read_keyword` or `with_heads_its_statement`:
  - `EXPLAIN ANALYZE stmt` and `EXPLAIN (ANALYZE …) stmt` run the statement
    in Postgres and MySQL, so they take its effect. SQLite's `EXPLAIN` never
    runs, so it stays `Read`.
  - `SELECT … INTO` (a top-level `INTO`) is `Write`.
  - A Postgres `WITH` query that changes rows (`WITH d AS (DELETE …) SELECT`)
    counts at its worst part's effect.
  - `PRAGMA name(arg)` is `Read` only for the pragmas that take an argument to
    look something up (`table_info`, `index_list`, `foreign_key_check`, …).
    For a setting, SQLite reads `PRAGMA journal_mode(WAL)` as
    `PRAGMA journal_mode = WAL`, so it is `Write`. `optimize`,
    `wal_checkpoint`, `incremental_vacuum` and `shrink_memory` act even
    with no argument, so they are `Write`. The spec's test asks for
    `PRAGMA x(y)` to be `Read`, so it uses `PRAGMA table_info(t)`.
  - `START TRANSACTION` and Postgres `ABORT` are `Transaction`. `MERGE` is
    `Write`. A leading `(`, as in `(SELECT 1) UNION (SELECT 2)`, is skipped.
- A trailing `;` doesn't count, so `effect` takes a statement's text with or
  without one. Callers can pass `Statement::text` as it comes.
- Review round 1:
  - A trigger no longer tracks BEGIN/END depth, which the spec asked for. It
    ends at `;`, `END`, `;` in a row, which is how SQLite's own
    `sqlite3_complete` decides. Depth counting broke when SQLite allowed
    `begin` or `end` as a name (`CREATE TRIGGER begin …`, `SET end = 1`).
    `CASE … END` still doesn't end a trigger, because its `END` never
    follows a `;`. `EXPLAIN CREATE TRIGGER` counts as a trigger too.
  - Bind parameters are their own token kind and never a keyword: SQLite
    `:name`, `@name` and `$name` (with Tcl's `::` and `(…)` suffix),
    Postgres `$1`, MySQL `@name` and `@@name`.
  - A quoted PRAGMA name counts as the name it quotes. `EXPLAIN (ANALYZE
    FALSE|OFF|0)` doesn't run its statement. `WITH` is read by position
    (name, column list, `AS`, `[NOT] MATERIALIZED`, query), so a query
    named `materialized` works.
- Review round 2: SQLite and MySQL parameter names may hold `$` (`$a$(a;b)`).
  The value of an `EXPLAIN (ANALYZE …)` option is read as Postgres reads a
  boolean option: integer 0 in any spelling (`00`, `0x0`, `0_0`, `-0`), or
  `false`/`off` as a word, `'…'`, `"…"`, `E'…'` with its escapes, or
  `$tag$…$tag$`. A value it can't read (such as `U&'…'`) leaves ANALYZE on,
  which is the safe side.
