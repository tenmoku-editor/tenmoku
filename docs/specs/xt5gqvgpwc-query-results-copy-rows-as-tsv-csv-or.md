---
task_uid: "01m9cd5bzyn6sb13xt5gqvgpwc"
task: "T2412"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-db tests csv_quotes_as_rfc4180, json_keeps_types_and_dedupes_names and run_all_streams_every_row pass"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::query_results_export::export_writes_every_row_not_just_loaded, ::copy_rows_as_json, ::exporting_a_write_is_refused and ::cancel_stops_an_export_and_leaves_no_file pass"
    required: true
    manual: false
  - id: "C3"
    text: "command_catalog_tests, typed_command_ids_tests and user_docs_fresh list results.export and the results.copy_rows_* commands"
    required: true
    manual: false
---

# Query results: copy rows as TSV, CSV or JSON, and export every row of a result (not only those loaded) to a CSV or JSON file, cancellable

# Query results: copy a cell or rows as TSV, CSV or JSON, and export every row of a result to a CSV or JSON file

Card 8 of 10 of phase 1 of the database feature (user request 2026-12-09:
"results grid with paging, sort, copy and export (CSV/JSON)"). The grid already
copies the focused cell (card 3). This card adds copying rows and exporting a
whole result, including rows not yet loaded, to a file.

## What to build

### `crates/fe-db/src/export.rs` (headless)

- `pub fn write_csv(out: &mut impl Write, columns: &[Column], rows: &[Row]) -> io::Result<()>`
  follows RFC 4180: comma-separated, CRLF line ends, fields quoted when they
  hold `"`, `,`, CR or LF, and `"` doubled. NULL is empty, and a blob is hex.
  The header row is written once by `write_csv_header`.
- `pub fn write_json(…)` writes an array of objects keyed by column name.
  Duplicate column names get `_2`, `_3` suffixes. Integers, reals and NULL
  keep their JSON types, and a blob is a hex string. The writer is streaming,
  `begin`/`rows`/`end`, so a million rows never sit in memory at once.
- `pub fn tsv_line(row: &Row) -> String`, for the clipboard: tabs and newlines
  in a value become spaces.
- `Database::run_all(sql) -> RunAll`: a fresh run of one statement that hands
  every page to a callback until done. It is cancellable through `interrupt`.

### `crates/fe-workbench/src/query_results_view.rs`

- **Copy Rows as TSV / CSV / JSON** goes in the view's ⋯ menu and context menu,
  and in the palette as `results.copy_rows_tsv`, `results.copy_rows_csv` and
  `results.copy_rows_json`. It copies the selected rows, or all loaded rows,
  with headers. Add row selection to `DataTable` only if card 3 lacks it;
  otherwise this is "all loaded rows" and the menu says so.
- **Export Results…** (`results.export`):
  - The OS save dialog (`cx.prompt_for_new_path`) suggests `<table or
    file>-results.csv`. The format follows the extension (`.csv` or `.json`,
    else CSV).
  - It re-runs the result's statement through `run_all` on the background
    executor, writing to a temp file beside the target, then
    `kiln_core::platform::fs::write_atomic`-style rename. Use `write_atomic`'s
    temp naming if it exposes it; otherwise write the temp and rename it as it
    does.
  - The header shows "Exporting… 120,000 rows" with **Cancel**, then "Exported
    1,234,567 rows to people.csv" with **Reveal in Finder / Show in Folder**
    (the existing reveal command).
  - Exporting a non-read statement is refused ("Only queries can be
    exported"), because re-running it would repeat its writes.

## Files

- `crates/fe-db/src/export.rs`
- `crates/fe-db/src/connection.rs`
- `crates/fe-db/src/sqlite.rs`
- `crates/fe-db/src/lib.rs`
- `crates/fe-db/tests/export.rs`
- `crates/fe-workbench/src/query_results_view.rs`
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/tests/query_results_export.rs`
- `crates/fe-workbench/src/tests/mod.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/l10n/en-US/databases.ftl`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `docs/user/src/reference/commands.md`

## Precedent

- `write_atomic` users, such as `debug_breakpoints.rs`.
- The OS save dialog in the workbench's Save As (`save_commands.rs`).

## Reuse

- `fe_db::effect` (card 1), to refuse exporting writes.
- The existing reveal-in-OS command (`path_commands.rs`).
- `write_atomic` (`kiln/crates/kiln-core/src/platform/fs.rs:169`).
- `serde_json`, already a dependency.

## Tests

`crates/fe-db/tests/export.rs`:

- `csv_quotes_as_rfc4180`: values with `,`, `"`, CR/LF and NULL.
- `json_keeps_types_and_dedupes_names`: `SELECT 1 AS a, 1.5 AS a, NULL AS b,
  x'00ff' AS c` gives `[{"a":1,"a_2":1.5,"b":null,"c":"00ff"}]`.
- `run_all_streams_every_row`: 25,000 rows reach the writer in pages, and the
  file has 25,001 lines.

`crates/fe-workbench/src/tests/query_results_export.rs`:

- `export_writes_every_row_not_just_loaded`: 1,234 rows with 500 loaded; the
  CSV has 1,235 lines.
- `copy_rows_as_json`.
- `exporting_a_write_is_refused`.
- `cancel_stops_an_export_and_leaves_no_file`.

## Implementation notes

### Choices

- **No row selection.** `DataTable` has none (only a focused cell), so the
  copy commands copy all loaded rows, in the grid's sorted order, and their
  titles say "Copy Loaded Rows".
- **Export uses its own read-only connection**, not the view's, so the grid's
  paging and later runs don't end it. Where that connection could give other
  rows it refuses: inside a transaction, or when the run's statements saw
  TEMP objects, an attached database or a result-changing `PRAGMA`, or read a
  `PRAGMA` (also as a `pragma_…` table) or a connection counter
  (`Run::session_only`, noted by SQLite's authorizer, so views count too).
  Every `PRAGMA` read refuses, schema lookups like `table_info` included.
- **Export runs the statement again**, so the file is in the query's order,
  not the grid's sort.
- **JSON** can't say infinity, so an infinite real is `null`.
- The rename happens on the foreground, so Cancel can't race it.
- `serde_json` was added to `fe-db` (scope extended by the lead).

### Reused

`fe_db::effect`, `fe_db::statements`, `serde_json`,
`kiln_core::platform::replace_file`, `PopupMenu`, `Button`,
`clipboard::write_text`, the project tree's reveal strings and `RevealSeam`,
and the `sql_run` test fixture. `sql.cancel` now shares
`Workbench::shown_results` with the `results.*` commands.

### Copies to factor out (homes outside this task's scope)

- `TempFile` (`query_results_view.rs:171`) repeats the temp naming of
  `write_atomic` (`kiln/crates/kiln-core/src/platform/fs.rs:169`), which only
  takes whole bytes. It wants a streaming variant there.
- Reveal through `RevealSeam`, else `App::reveal_path`:
  `path_commands.rs:124`, `project_panel_os.rs:62`, `crash_notice.rs:450` and
  `query_results_view.rs:1396`. The Finder / File Manager title choice is also
  `project_panel_os.rs:25`, private to the project panel.
- The `PopupMenu` open, input and render plumbing
  (`query_results_view.rs:1423`) follows `databases_panel.rs:700`.
