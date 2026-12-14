---
task_uid: "01m9cd56a3j0yg0jv0t6zcx2xm"
task: "T2410"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::sql_run::cmd_enter_runs_the_statement_at_the_caret, ::a_selection_runs_its_statements and ::no_statement_at_the_cursor pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::sql_run::the_first_run_asks_for_a_connection_and_remembers_it, ::errors_show_in_the_results, ::create_table_refreshes_the_explorer and ::open_table_from_the_panel pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test tests::sql_run::cancel_interrupts_a_long_query passes: Cancelled within 1 s, and the next run works"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests tests::query_results_view::rows_page_in_as_the_grid_scrolls, ::sorting_loaded_rows_says_so_while_more_remain, ::nulls_blobs_and_numbers_are_drawn_as_such, ::the_row_cap_stops_fetching and ::transactions_show_a_badge pass"
    required: true
    manual: false
  - id: "C5"
    text: "fe-workbench test tests::sql_run::not_offered_in_remote_windows and fe-keymap test sql_run_keys pass; command_catalog_tests, typed_command_ids_tests and user_docs_fresh pass"
    required: true
    manual: false
---

# Run SQL: cmd-enter runs the statement at the caret or the selection against the file's chosen connection, with results in a paged, sortable grid below the editor and Cancel

# Run SQL: cmd-enter runs the statement at the caret or the selection against the file's connection, with results in a paged grid below and Cancel

Card 6 of 10 of phase 1 of the database feature (user request 2026-12-09). This
is the card that makes it useful. In a `.sql` editor, **Database: Run
Statement** (`cmd-enter` on macOS, `ctrl-enter` elsewhere) runs the statement
at the caret, or the selection's statements, against the connection chosen for
the file. Results open in a pane below the editor: a virtualised grid that
loads more rows as it scrolls, sorts loaded rows by a header click, and can be
cancelled while running. Enter on a table in the Databases panel opens that
table's rows the same way.

## What to build

### `crates/fe-workbench/src/sql_run.rs`

- **The gate.** An editor whose path ends `.sql` (any case) or whose language
  is `sql` gets the key-context flag `sql`. This works without the SQL grammar
  installed. Notebook's `FLAG` does the same (`notebook.rs`).
- **The file's connection.**
  - `sql.choose_connection`, "Database: Choose Connection for This File…", is a
    picker of saved connections, with "Add SQLite Database…" last.
  - The choice is kept per canonical path in
    `<state dir>/databases/files.json`, written with `write_atomic`. An
    untitled buffer keeps it in memory.
  - A status bar item (`StatusBar::set_item`, as `notebook.kernel`) shows
    `⛁ <name>` (the `database` icon) on the active gated editor. Clicking it
    runs the picker.
  - A run with no connection opens the picker first, then runs.
- **`sql.run`**, "Database: Run Statement" (context `editor && sql && !remote`):
  - selection empty: `fe_db::statement_at` (card 1) at the primary caret;
    `None` says "No statement at the cursor";
  - otherwise `statements_in` over the primary selection.

  The text is sent to `Database::run` (card 2). Flashing the statement's range is
  optional. fe-gpui's yank flash (`view.rs:197`) is `pub(crate)`, so don't
  widen fe-gpui for it here; leave it as a follow-up in Implementation notes.
- **`sql.cancel`**, "Database: Cancel Query", calls `Database::interrupt`.
- **Keys** in `crates/fe-keymap/keymaps/fastedit.toml`, beside the notebook
  block, with a comment:
  - `secondary-enter` → `sql.run` in `editor && sql`, in vim's normal and
    insert modes alike, as notebook's `ctrl-enter` is. It is later than the
    editor's own binding, so it takes it over in SQL editors only.
  - No key for cancel; the button and the palette suffice.

### `crates/fe-workbench/src/query_results_view.rs`

A pane item (`fe_gpui` `PaneItem`), opened as the Markdown preview opens beside
its source (`markdown_preview.rs:432`), but in the pane **below**
(`neighbour(&pane, Direction::Down)`, split off if none):

- one view per source editor; a rerun reuses it;
- not kept in saved layouts, with no path;
- title "Results: <file name>".

**Header:**

- the connection name and the `read-only` / `production` badges;
- the statement's first line, cut to 80 chars;
- the state:
  - "Running… 1.2 s" with a **Cancel** button (the duration ticks once a
    second);
  - "12 rows · 4 ms";
  - "500 rows · more" while `more`;
  - "3 rows changed";
  - "Cancelled";
  - the engine's message on the error tint, prefixed by the statement number
    when the run had several;
- an "In transaction" badge while `in_transaction()`.

**Result sets.** A run whose statements return several result sets shows a
kiln-ui `SegmentedControl` (`segmented.rs`), one segment per set
("1: SELECT … users"). Statements without rows are summarised in one line
("2 statements changed 5 rows").

**The grid.** A kiln-ui `DataTable` (card 3) over the loaded rows:

- row numbers in the gutter;
- NULL muted as `NULL`;
- integers and reals right-aligned;
- text cut at 4 KiB for display;
- a blob as `<blob 1.2 KB>`.

`DataTableEvent::NearEnd` asks `Run::fetch(500)` while `more`. At 100,000
loaded rows it stops, with the note "Showing the first 100,000 rows. Export to
get them all." (export is card 8).

A header click cycles ascending, descending, then unsorted over the loaded
rows: stable, numbers before text, NULLs last. While `more`, the header line
adds "sorted the loaded rows".

**After a run.** A statement whose effect (card 1) is `Schema` refreshes the
connection's cached schema and the panel, so a `CREATE TABLE` shows at once.

### The panel

`databases_panel.rs`: **Open Table** (`database.open_table`, Enter or a
double-click on a table or view) opens a scratch `SELECT * FROM "db"."t"` run
against that connection. Its results view is titled "Results: t". No buffer is
made.

## Files

- `crates/fe-workbench/src/sql_run.rs`
- `crates/fe-workbench/src/query_results_view.rs`
- `crates/fe-workbench/src/databases_panel.rs`
- `crates/fe-workbench/src/databases_store.rs`
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-workbench/src/workbench.rs`
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/tests/sql_run.rs`
- `crates/fe-workbench/src/tests/query_results_view.rs`
- `crates/fe-workbench/src/tests/mod.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/l10n/en-US/databases.ftl`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `crates/fe-keymap/keymaps/fastedit.toml`
- `crates/fe-keymap/tests/sql_run_keys.rs`
- `docs/user/src/reference/commands.md`

## Precedent

- The notebook's run-at-caret and kernel status:
  - its flag, commands and status item are in `notebook.rs`;
  - its bindings are at `fastedit.toml:3021-3034`;
  - for the landing commit, see `git log --diff-filter=A -- crates/fe-workbench/src/notebook.rs`.
- The Markdown preview (`markdown_preview.rs`) for a pane item beside its
  source.
- T2320 for a grid pane item.

## Reuse

- kiln-ui `DataTable` (card 3) and `SegmentedControl` (`segmented.rs:3`).
- kiln-shell `Picker`/`PickerDelegate` (`kiln/crates/kiln-shell/src/picker.rs:92`)
  for the connection picker.
- `StatusBar::set_item` (`status_bar.rs:253`).
- The Markdown preview's neighbour/split logic. Factor it into a shared helper
  if copying it would be needed.
- fe-db `statement_at`, `statements_in`, `effect` and `Database`.

## Tests (new files)

`crates/fe-workbench/src/tests/sql_run.rs`:

- `cmd_enter_runs_the_statement_at_the_caret`: `q.sql` holds
  `SELECT 1 AS a;\nSELECT name FROM users;`. With the caret on line 2 and the
  connection chosen, the results view below shows column `name` and 3 rows.
- `a_selection_runs_its_statements`: selecting both lines gives two segments.
- `the_first_run_asks_for_a_connection_and_remembers_it`: the picker opens.
  After choosing, the status item names it, and a reopened window's `q.sql`
  runs without asking.
- `no_statement_at_the_cursor`: on a blank line between statements, the toast
  says "No statement at the cursor".
- `cancel_interrupts_a_long_query`: a recursive CTE runs; `sql.cancel` shows
  "Cancelled" within 1 s, and the next run works.
- `errors_show_in_the_results`: `SELECT * FROM nope` shows SQLite's
  `no such table: nope` on the error tint.
- `create_table_refreshes_the_explorer`.
- `open_table_from_the_panel`: Enter on `users` opens "Results: users" with its
  rows.
- `not_offered_in_remote_windows`: `sql.run` isn't in a remote window's
  palette.

`crates/fe-workbench/src/tests/query_results_view.rs`:

- `rows_page_in_as_the_grid_scrolls`: 1,234 rows show 500, then all after
  scrolling to the end, and the header goes from "500 rows · more" to
  "1,234 rows".
- `sorting_loaded_rows_says_so_while_more_remain`.
- `nulls_blobs_and_numbers_are_drawn_as_such`.
- `the_row_cap_stops_fetching`: with the cap lowered through a test seam to
  1,000, the note shows.
- `transactions_show_a_badge`.

`crates/fe-keymap/tests/sql_run_keys.rs`: `secondary-enter` resolves to
`sql.run` in `editor && sql`, and to the editor's own command elsewhere.

## Implementation notes

**Reused or extended.** kiln-ui `DataTable` (with `CellStyle::Muted`/`Number`
and `NearEnd`), `SegmentedControl`, kiln-shell `Picker`/`PickerDelegate` (as
`line_ending_picker.rs` uses it), `StatusBar::set_item`/`StatusItem`, the
store's one run `Database` a connection (`DatabasesStore::database`; schema
reads keep their own), `Workbench::refuse_remote_databases`,
`Workbench::selected_database_node` (now `pub(crate)`), and
`add_sqlite_database`, extended as `add_sqlite_database_then` so the picker's
Add SQLite Database… chooses the file it adds. Test fixtures reuse
`remote_no_ai::opened`, `remote_no_ai::palette_ids`,
`databases_panel`'s `sql` (both now `pub(super)`, one word each in those two
test files) and `terminal_tabs_tests::until`.

**Shared helper.** The Markdown preview's and the CSV table view's "pane to
the side, split off if none" logic is now `Workbench::place_beside` in
`workbench.rs`; the results view uses it with `Direction::Down`. The two
older copies (`markdown_preview.rs:463`, `csv_table_view.rs:981`) are out of
this card's scope and still have their own: a follow-up can switch them.

**Copies recorded for a follow-up** (their shared homes are out of scope):

- `query_results_view.rs:275` `grouped` is a fifth copy of thousands
  grouping, beside `csv_table_view.rs:886`, `outline_panel.rs:536`,
  `buffer_lines_picker.rs:449` and `todo_picker.rs:701` (T2320's F9).
- `markdown_preview.rs:463` and `csv_table_view.rs:981` could call
  `Workbench::place_beside` (above).

**Choices the spec left open.**

- The gate: a remote window flags no editor `sql`, so its secondary-enter
  stays the editor's own, besides the commands' `!remote`.
- `sql.cancel` is `workbench && !remote`: it acts on the active results view
  or the active editor's, and the button calls it too. It drops the view's
  own `Run`, which fe-db stops by that run's flag alone, so a later run on
  the same connection, from another view, is never stopped by an older one
  (`Database::interrupt` would stop whichever is current). Fetching another
  page counts as running: the timer, Cancel and `sql.cancel` come back until
  it arrives.
- Only a run's last statement keeps its cursor: fe-db's worker waits for
  `fetch` or `next_statement` on a statement with more rows, so an earlier
  statement with more than one page is cut there, with a note, and the run
  goes on. Reaching the row cap also lets the cursor go.
- A newer run on the same connection ends a view's held cursor; that view
  keeps what it shows rather than reading "Cancelled".
- `DROP` and `ALTER … DROP` refresh the schema too, as `CREATE` does. The
  refresh comes as each such statement is done, not when the run finishes
  (a last `SELECT` holding rows may not finish for long), and only for a
  connection whose schema has been read.
- Runs and schema reads use two `Database`s a connection: a run's held
  cursor would otherwise queue every schema read (the panel's refresh too)
  behind it. Runs share theirs, so statements from every SQL editor on a
  connection share its transaction.
- The In transaction badge reads the run's `Database` as it draws, and each
  statement done redraws every results view on that connection, so BEGIN in
  one editor and COMMIT in another both show everywhere; a rerun against
  another connection reads that one's.
- Sorting compares an integer with a real exactly (`integer_real`), not by
  turning the integer into a real, which above 2^53 rounds.
- The status item reads "No Connection" on a SQL editor with none chosen, so
  the picker is a click away.
- The statement range flash is left out: fe-gpui's yank flash
  (`view.rs:197`) is `pub(crate)`. A follow-up could widen it.

**Scope.** `docs/user/src/reference/keyboard-shortcuts.md` is regenerated by
`gen_user_docs` for the new binding, which `user_docs_fresh` (C5) checks.
fe-gpui's default-keymap pins name fe-workbench's bindings, as they do the
notebook's: `command_tests.rs` (`table_is_the_only_binding_source`),
`keymap_tests.rs` (`default_keymap_matches_the_old_table`) and
`vim/tests.rs` (`vim_layer_of_the_default_keymap`) each list `sql.` now, one
line apiece; the gate failed on them without it.
