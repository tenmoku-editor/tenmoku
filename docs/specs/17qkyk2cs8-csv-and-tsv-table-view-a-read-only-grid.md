---
task_uid: "01m8teabsn1xn59s17qkyk2cs8"
task: "T2320"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::csv_table_view::the_view_shows_the_files_records passes: people.csv (header and 5 records) opens a view to the side titled people.csv (Table) with 3 columns, 5 rows and their line numbers; a quoted field holding a comma and a newline is one cell; tests::csv_table_view::a_tsv_file_works_too passes for a .tsv"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::csv_table_view::sorting_orders_rows_and_leaves_the_file_alone passes: a numeric column sorts 2 before 10, a text column a2 before a10, a third click restores file order, and the buffer's text and dirty state are unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test tests::csv_table_view::filtering_keeps_matching_rows passes: typing ali keeps the Alice and Natalie rows and the toolbar reads 2 of 5 rows; tests::csv_table_view::edits_reach_the_view passes: a record added in the source appears after the delay, still sorted and filtered"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench test tests::csv_table_view::a_double_click_selects_the_field_in_the_text passes: double-clicking row 3's name cell selects that field's bytes in the source editor and focuses it"
    required: true
    manual: false
  - id: "C5"
    text: "command_catalog_tests and typed_command_ids_tests list csv.show_table_to_side; cargo nextest run -p fastedit --test user_docs_fresh passes"
    required: true
    manual: false
---

# CSV and TSV table view: a read-only grid of the file to the side, sorted by a header click and filtered by a search field, following edits, a double-click selecting the field in the text

# CSV and TSV table view: a sortable, filterable grid beside the file

User request (2026-12-02): CSV/TSV table mode with a "sort/filter view, while
the file stays plain text and editing still works". The table mode card
aligns the text in the editor (and adds `csv_records.rs`, the record
parser). Sorting and filtering can't happen in the text without rewriting
it, so they happen in a read-only grid beside it, as the Markdown preview
sits beside its source.

## Change

New view `crates/fe-workbench/src/csv_table_view.rs`, a pane item, opened by
`csv.show_table_to_side`, "CSV: Open Table View to the Side" (context
`editor`, csv and tsv editors only). It opens in the pane to the right,
split off if there's none, focus moving to the grid. A view of the same
source already there is shown instead. Placement and lifetime are as
`markdown_preview.rs`'s: no path, follows only its source, keeps its last
table once the source closes, not kept in saved layouts. Title:
"people.csv (Table)".

- **Grid.** Read with `csv_records::records` on the background executor,
  and again when the source's edits have been quiet for 150 ms. A leading
  column gives each record's line number in the file. Then one column per
  field, as wide as its widest cell up to 40 chars (wider cells end in an
  ellipsis; the full text is the tooltip). Columns get the same colours as
  the editor's rainbow columns (the theme's syntax colours for columns
  0-16 that `csv.scm` uses). Virtualised rows (`uniform_list`), so a 50,000
  record file scrolls smoothly. Over 50,000 records, the first 50,000 show
  with a note.
- **Header.** The first record is the header, pinned over the grid.
  "First Row Is Header" in the view's toolbar turns that off (then columns
  are named 1, 2, 3).
- **Sort.** A click on a column's header cycles ascending, descending,
  unsorted, marked by an arrow. Sorting is stable and on one column.
  Numeric when every non-empty cell parses as a number, else
  case-insensitive natural order (`a2` before `a10`). Empty cells sort
  last both ways. The file is never changed.
- **Filter.** A field in the toolbar keeps the rows where any cell
  contains its text, ignoring case. The toolbar shows "120 of 3,400 rows".
  Sort and filter survive the source's edits and re-reads.
- **Back to the text.** Double-click or Enter on a cell selects that field
  in the source editor, scrolls to it and focuses it.
- **Keys.** Arrows move the cell focus; Home and End go to the row's ends,
  Page Up and Down page. cmd-F (ctrl-F) focuses the filter. cmd-C (ctrl-C)
  copies the focused cell's text.
- **Assistive technology.** The grid is a Table with row and cell nodes.
  Each cell is named "<header>: <text>, row <line>". A header button's
  name includes its sort state.
- Read-only: there's no cell editing here (edit in the text).
- Strings in `l10n/en-US/csv.ftl` (the table mode card's), the title in
  `commands.ftl`.

## Tests (new file `crates/fe-workbench/src/tests/csv_table_view.rs`, declared in `src/tests/mod.rs`)

- `the_view_shows_the_files_records`: `people.csv` with a header and 5
  records opens a view to the side titled "people.csv (Table)" with 3
  columns, 5 rows and their line numbers. A quoted field holding a comma
  and a newline is one cell.
- `sorting_orders_rows_and_leaves_the_file_alone`: a numeric column sorts
  2 before 10. A text column sorts `a2` before `a10`. A third click
  restores file order. The buffer's text and dirty state are unchanged.
- `filtering_keeps_matching_rows`: typing `ali` keeps the rows with
  `Alice` and `Natalie` in any cell, and the count reads "2 of 5 rows".
- `edits_reach_the_view`: adding a record in the source shows it after the
  delay, still sorted and filtered.
- `a_double_click_selects_the_field_in_the_text`: double-clicking row 3's
  `name` cell selects that field's bytes in the source and focuses it.
- `a_tsv_file_works_too`: the same for a `.tsv`.

`command_catalog_tests.rs` and `typed_command_ids_tests.rs` list the
command; `docs/user/src/reference/commands.md` is regenerated
(`cargo nextest run -p fastedit --test user_docs_fresh` passes).

## Implementation notes

- **Reused.** The Markdown preview's placement and lifetime
  (`markdown_preview.rs`: the split-off-to-the-right path, the version
  check and delayed re-read, `themed` mirrors its palette handling);
  `csv_table.rs`'s `Kind` (now `pub(crate)`), `MAX_RECORDS` and
  `MAX_WIDTH`; `csv_records::records` and `unquote`; kiln-ui's
  `TextField` (filter), `Checkbox` (First Row Is Header), `nav_key` and
  `page_rows` (arrow, page and Enter keys), `node`/`node_with` (a11y),
  `tooltip_text`; `test_commands::on_workbench` to run the command;
  `reassigned_underline`'s `workbench`/`open`/`write` test helpers;
  `EditorView::select_and_reveal` for going back to the text.
- **Command.** `Workbench`'s one `#[kiln::command]` block lives in
  `workbench_commands.rs`, out of scope, so the command is declared on a
  marker type in `csv_table_view.rs` with a global listener, as
  `path_commands.rs` and `save_commands.rs` do.
- **Colours.** `csv.scm` cycles 8 highlights over columns 0–15; the view
  keeps the same list (`RAINBOW`) since the query file is the only other
  copy.
- **Counts.** kiln-l10n has no locale number formatting, so the toolbar's
  `3,400` is grouped in Rust (`grouped`) and passed as a string, with the
  total also passed as a number for the plural.
- **Carried T2319 F4/F5 fixed** in `csv_table.rs` (`cells`): text between
  tabs is measured as a whole with `UnicodeWidthStr` (composed emoji are
  2 wide) while tab stops still count chars; every record's final field
  now sets its column's width (as if a separator followed) but is never
  padded. New unit tests cover ragged CSV and TSV and composed emoji in
  CSV and multi-column TSV.
