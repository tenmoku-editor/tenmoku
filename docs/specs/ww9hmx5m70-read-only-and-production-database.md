---
task_uid: "01m9cd590fgmgszsww9hmx5m70"
task: "T2411"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::sql_safety::read_only_refuses_before_running (nothing runs, file byte-identical) and ::reads_run_on_read_only pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::sql_safety::production_asks_and_cancel_runs_nothing, ::destructive_statements_are_listed_first and ::production_reads_dont_ask pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test tests::sql_safety::toggles_persist_and_reopen passes; command_catalog_tests, typed_command_ids_tests and user_docs_fresh list database.toggle_read_only and database.toggle_production"
    required: true
    manual: false
---

# Read-only and production database connections: writes refused before they run on read-only, and a Cancel-default confirmation listing the statements (destructive first) on production

# Read-only and production connections: writes refused before they run on read-only, and a confirmation on production naming the statement

Card 7 of 10 of phase 1 of the database feature (user request 2026-12-09: "safe
defaults: confirm destructive statements on connections marked production;
read-only connections"). Connections already carry `read_only` and `production`
flags (card 4), and a read-only SQLite connection is opened read-only (card 2).
This card adds the commands to set the flags and the policy at run time.

- On a read-only connection, a run whose statements aren't all read-only is
  refused before anything runs. The message names the first offender: "This
  connection is read-only: statement 2 is a DELETE".
- On a production connection, a run with any statement that isn't read-only
  asks first.

## What to build

- **Commands** (typed, context `!remote`; they act on the panel's selected
  connection, or the active SQL file's):
  - `database.toggle_read_only`, "Database: Toggle Read-Only";
  - `database.toggle_production`, "Database: Toggle Production".

  Turning read-only off on a SQLite connection reopens it read-write. A run in
  progress finishes first; the toggle waits for it, saying "Waiting for the
  running query".

  Badges update in the panel and the results header. A production connection's
  results header and status item use the warning tone.
- **The policy**, in `sql_run.rs`, before `Database::run`:
  - Classify each statement with `fe_db::effect` (card 1). `Unknown` counts as
    a write.
  - **Read-only:** the first statement that isn't `is_read_only()` refuses the
    whole run, and nothing runs. The message goes in the results header on the
    error tint, naming its number and kind (DELETE, DROP TABLE, an unknown
    statement). SQLite's own read-only refusal stays as the backstop.
  - **Production:** if any statement isn't read-only, `window.prompt` (kiln-ui
    prompt renderer) asks first.
    - Title: "Run on production?"
    - Detail: the connection name, and each such statement's first line, at
      most 5 then "and N more".
    - A destructive statement (`Effect::Destructive`) is listed first, as
      "DELETE without WHERE: DELETE FROM users".
    - Buttons are **Cancel** (the default) and **Run**, with Cancel given
      Enter and Escape as the prompt docs describe.
    - Cancel runs nothing.
  - On a connection that is neither read-only nor production, nothing is asked.

## Files

- `crates/fe-workbench/src/sql_run.rs`
- `crates/fe-workbench/src/databases_panel.rs`
- `crates/fe-workbench/src/databases_store.rs`
- `crates/fe-workbench/src/query_results_view.rs`
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/tests/sql_safety.rs`
- `crates/fe-workbench/src/tests/mod.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/l10n/en-US/databases.ftl`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `docs/user/src/reference/commands.md`

## Precedent

A confirm before a risky action with `window.prompt`:
`crates/fe-workbench/src/agents_panel.rs:323` and `disk_sync.rs:566`.

## Reuse

- `fe_db::effect`.
- The kiln-ui prompt renderer (`kiln/crates/kiln-ui/src/prompt.rs`), with
  Cancel as the default as it documents.
- The flags and store from card 4.

## Tests (new file `crates/fe-workbench/src/tests/sql_safety.rs`)

- `read_only_refuses_before_running`: on a read-only connection, running
  `SELECT 1; DELETE FROM users;` shows "…statement 2 is a DELETE". The SELECT
  didn't run (no result set), and the file is byte-identical.
- `reads_run_on_read_only`: `SELECT` and `PRAGMA table_info(users)` run.
- `production_asks_and_cancel_runs_nothing`: on production, `UPDATE users SET
  n = 1` opens the prompt with the statement listed. Cancel leaves the rows
  unchanged; Run changes them.
- `destructive_statements_are_listed_first`.
- `production_reads_dont_ask`.
- `toggles_persist_and_reopen`: toggle read-only off, and an INSERT works.
  Toggle production on and reload the store, and the flag is kept.
- `command_catalog_tests` and `typed_command_ids_tests` list both commands.

## Implementation notes

- Reused: `fe_db::effect` and `statements`, `window.prompt` with the kiln-ui
  prompt's "Cancel" title rule, the card 4 store and flags, `StatusItem::tone`,
  `BadgeTone::Warning`, and the `tests::sql_run` fixture.
- The toggles act on the panel's selection while the panel has focus, else the
  active SQL file's connection, else the panel's selection.
- Only turning read-only off waits for a running query; turning it on applies
  at once. Asking again while it waits leaves the connection read-only.
- A connection is reopened by the next run after its flag changes. A read-write
  one with an open transaction is kept until that ends, so nothing is rolled
  back; the policy refuses writes on it meanwhile.
- Results views hold the run's database weakly, so the store closes it.
- Carried from T2410: F2 (the store refreshes the schema once a run is over),
  F8 (schema reads also go through the run connection), F9, F10 are fixed.
- F7 is left, its other copies being outside the scope: `grouped`
  (`query_results_view.rs`, `csv_table_view.rs:886`) wants one shared helper,
  and `markdown_preview.rs:463` and `csv_table_view.rs:981` should use
  `Workbench::place_beside`.
- Review cj6jm5 F1: the flags are read again in `QueryResultsView::opened`,
  just before `Database::run`.
- Review cj6jm5 F2: `fe_db::kind`, on `fe_db`'s lexer, names a statement's
  kind.
