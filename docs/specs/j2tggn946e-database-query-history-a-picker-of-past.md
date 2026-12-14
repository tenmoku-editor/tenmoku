---
task_uid: "01m9cd5eqgqvpds3j2tggn946e"
task: "T2413"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::sql_history::runs_are_recorded_newest_first, ::enter_inserts_at_the_caret and ::alt_enter_inserts_and_runs pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::sql_history::history_is_capped, ::refused_runs_are_not_recorded and ::clear_asks_then_empties pass"
    required: true
    manual: false
  - id: "C3"
    text: "command_catalog_tests, typed_command_ids_tests and user_docs_fresh list sql.history and sql.clear_history"
    required: true
    manual: false
---

# Database: Query History: a picker of past runs with connection, age, rows and outcome; Enter puts the statement back at the caret, alt-enter runs it

# Query history: a picker of past runs with their connection, time, rows and outcome; Enter puts the statement back at the caret

Card 9 of 10 of phase 1 of the database feature (user request 2026-12-09:
"query history"). Every run from Run SQL (card 6) is recorded. **Database:
Query History…** lists them newest first, so a statement run last week can be
found and run again.

## What to build

### `crates/fe-workbench/src/sql_history.rs`

- **Recording.** When a statement finishes, `sql_run.rs` appends one entry:
  - `sql`: the statement's text, at most 64 KiB;
  - `connection`: its id and name;
  - `at`: RFC 3339, via `kiln_core::platform::local_time` (T2401);
  - `elapsed_ms`;
  - `rows` or `changed`;
  - `ok` / the error's first line.

  Open Table runs are recorded too. A run refused by card 7's policy is not.
- **Storage.** Appended to `<state dir>/databases/history.jsonl`. At 1,000
  entries the file is rewritten with the newest 800 (`write_atomic`). A
  malformed line is skipped. The history holds statements, never credentials
  (phase 1 has none).
- **The picker.** `sql.history`, "Database: Query History…", is a kiln-shell
  `Picker` whose rows show:
  - the statement's first line, in the editor font;
  - then, dimmed, `<connection> · 3 h ago · 12 rows` or `· failed`, the
    failure on the error tone.

  The query matches fuzzily on the statement and connection name, as other
  pickers do.
  - **Enter** inserts the statement at the caret of the active SQL editor,
    followed by `;\n` if it lacks a `;`. With no SQL editor active, it opens a
    new untitled buffer with language `sql`, bound to the entry's connection,
    holding the statement.
  - **alt-enter** inserts it and runs it.
- **Clear Query History** (`sql.clear_history`) asks first, then empties the
  file.

## Files

- `crates/fe-workbench/src/sql_history.rs`
- `crates/fe-workbench/src/sql_run.rs`
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/tests/sql_history.rs`
- `crates/fe-workbench/src/tests/mod.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/l10n/en-US/databases.ftl`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `docs/user/src/reference/commands.md`

## Precedent

A picker over stored entries: `recent_picker.rs` (recents) and
`todo_picker.rs`, both kiln-shell `PickerDelegate`s.

## Reuse

- `kiln_shell::picker::{Picker, PickerDelegate}` (`kiln/crates/kiln-shell/src/picker.rs:92`).
- `kiln_core::platform::local_time` for times and relative ages; use whatever
  the recents picker uses for "3 h ago".
- `write_atomic`.

## Tests (new file `crates/fe-workbench/src/tests/sql_history.rs`)

- `runs_are_recorded_newest_first`: three runs, one failing, list newest first
  with rows and failure shown.
- `enter_inserts_at_the_caret`: the statement and `;\n` land at the caret of
  `q.sql`.
- `alt_enter_inserts_and_runs`.
- `history_is_capped`: 1,005 entries, through a seam that lowers the cap to 10
  then 8, keep the newest.
- `refused_runs_are_not_recorded`.
- `clear_asks_then_empties`.

## Implementation notes

- `query_results_view.rs` (added to scope) takes a run's events by way of
  `sql_history::follow`, a detached task that records and forwards them, so a
  view closed or rerun loses no entry. A run still going when the app quits
  is not recorded.
- A statement is recorded at its first `StatementDone` or `Error`. One
  holding rows is amended at its last page, at a later page's error, or, for
  a write, when ending it rolls it back; letting go of a query's rows leaves
  it. `rows` with `more` shows as `500+ rows`.
- alt-enter is taken by the picker with `intercept_keystrokes`, as
  `harpoon.rs` does: no command, no keymap change.
- alt-enter runs the history's statement itself (`run_statements`, split out
  of `run_sql`), so unfinished text around the caret isn't run with it.
- An untitled editor bound to a connection counts as SQL, as the SQL grammar
  may not be installed. `databases_panel.rs`'s toggles still use `is_sql`.
- Reused: `Picker`, `FilteredRows`, `joined_label`, `HighlightedLabel`,
  `commit_rows::ago`, `DatabasesStore::file_in`, `write_atomic`,
  `utc_rfc3339` / `days_from_civil`.
- Could be shared (outside this scope):
  - the test override of the state directory, `sql_history.rs`
    (`set_state_dir`) and `databases_store.rs` (`state_dir`);
  - `code_family`: `sql_history.rs` `render_match`, `find_regex_help.rs:520`,
    `git_log.rs:199`, `plugin_panel.rs:2288`;
  - opening an empty untitled tab: `sql_history.rs` `use_statement` and
    `workbench_files.rs` `new_file`;
  - reading an RFC 3339 stamp: `sql_history.rs` `seconds_at` and
    `fe-forge/src/github.rs:456`. `kiln_core` `local_time` could take it.
