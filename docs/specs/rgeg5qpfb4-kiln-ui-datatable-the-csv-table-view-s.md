---
task_uid: "01m9cd4vtdkswx13rgeg5qpfb4"
task: "T2407"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui tests data_table_draws_only_visible_rows, data_table_keys_move_the_focused_cell and data_table_header_click_and_sort_arrow pass"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-ui tests data_table_near_end_fires_once_per_growth, data_table_copies_the_focused_cell and data_table_cells_are_named_for_assistive_technology pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::csv_table_view::* (T2320) pass unchanged, and csv_table_view.rs draws with kiln_ui::DataTable (no grid rows of its own)"
    required: true
    manual: false
  - id: "C4"
    text: "cargo clippy --workspace in kiln/ is clean"
    required: true
    manual: false
---

# kiln-ui DataTable: the CSV table view's virtualised, sortable, accessible grid becomes a shared widget behind a TableModel, for the query results to reuse

# kiln-ui DataTable: the CSV table view's grid becomes a shared widget the query results will use

Card 3 of 10 of phase 1 of the database feature (user request 2026-12-09).
T2320 builds a virtualised, sortable, keyboard- and screen-reader-ready grid
inside `crates/fe-workbench/src/csv_table_view.rs`. The query results view
(card 6) needs the same grid. AGENTS.md says not to write a second one, so this
card moves T2320's grid into kiln-ui as `DataTable`, behind a model trait. The
CSV table view then draws with it, its behaviour and tests unchanged. Nothing
new shows to users.

## What to build

`kiln/crates/kiln-ui/src/data_table.rs`, exported from `lib.rs`:

```rust
pub trait TableModel: 'static {
    fn column_count(&self) -> usize;
    fn header(&self, column: usize) -> SharedString;
    fn row_count(&self) -> usize;
    fn cell(&self, row: usize, column: usize) -> TableCell;
    /// CSV's rainbow column colour.
    fn column_color(&self, _column: usize, _cx: &App) -> Option<Hsla> { None }
    /// A leading gutter: a CSV line number, a result row number.
    fn row_label(&self, _row: usize) -> Option<SharedString> { None }
}

pub struct TableCell {
    pub text: SharedString,
    pub style: CellStyle, // Normal, Muted (NULL), Number (right-aligned)
}

pub enum SortState { Ascending, Descending }

pub enum DataTableEvent {
    HeaderClicked(usize),
    CellActivated { row: usize, column: usize }, // double-click / Enter
    FocusMoved { row: usize, column: usize },
    NearEnd,
}
```

`NearEnd` is sent once when a row within 100 of the last is drawn, and again
after `row_count` grows. Paging uses it.

`DataTable<M: TableModel>` is a view:

- `set_sort(Option<(usize, SortState)>)` draws the arrow. Sorting itself is the
  host's: the CSV view sorts records, and the results view sorts loaded rows.
- `set_header_pinned(bool)`
- `focused_cell()`
- `scroll_to(row)`

Everything T2320 specifies for its grid moves here:

- `uniform_list` rows;
- column widths: as wide as the widest cell, up to 40 chars, with an ellipsis
  and the full text as the tooltip;
- the pinned header and the header arrow;
- the keys: arrows, Home/End, Page Up/Down, Enter, `cmd-C`/`ctrl-C` copying
  the focused cell;
- AccessKit: a Table with row and cell nodes, each cell named
  "<header>: <text>, row <label>", and the header buttons' names carrying the
  sort state.

The width measure looks at the first 2,000 rows and at rows as they come into
view, so a 100,000-row result doesn't measure everything up front. The CSV
view's widths for its fixtures must not change.

`crates/fe-workbench/src/csv_table_view.rs` keeps its toolbar, filter, header
toggle, sort logic and back-to-text. It implements `TableModel` over its
filtered and sorted records and draws `DataTable`. Its strings that move with
the grid (accessible names) move to kiln-ui's catalogue
(`kiln/crates/kiln-ui/l10n/en-US/kiln-ui.ftl`).

## Files

- `kiln/crates/kiln-ui/src/data_table.rs`
- `kiln/crates/kiln-ui/src/lib.rs`
- `kiln/crates/kiln-ui/src/tests/data_table.rs`
- `kiln/crates/kiln-ui/src/tests/mod.rs`
- `kiln/crates/kiln-ui/l10n/en-US/kiln-ui.ftl`
- `crates/fe-workbench/src/csv_table_view.rs`
- `crates/fe-workbench/l10n/en-US/csv.ftl`

kiln is its own workspace: run clippy with `--workspace` or `-p kiln-ui`.

## Precedent

T2320's own landing commit, its files and tests (it depends on T2320). For a
kiln-ui widget lifted from an app use, see the PopupMenu card (T2155), which
moved host-owned state out of fe-workbench into kiln-ui with `MenuModifiers`
and `MenuFocus`.

## Reuse

- `kiln-ui/src/list.rs` (`RowState`) and `nav.rs` (`nav_key`, `page_rows`) for
  row keys, as `tree.rs` uses them.
- `scroll_area::scrollbar`.
- Don't copy T2320's code: move it.

## Tests

- New: `kiln/crates/kiln-ui/src/tests/data_table.rs`, with a 3-column, 10,000-row
  stand-in model:
  - `data_table_draws_only_visible_rows`;
  - `data_table_keys_move_the_focused_cell`: arrows, Home/End, Page Down;
  - `data_table_header_click_and_sort_arrow`: `HeaderClicked(1)`;
    `set_sort(Some((1, Descending)))` puts the arrow in the a11y name;
  - `data_table_near_end_fires_once_per_growth`;
  - `data_table_copies_the_focused_cell`;
  - `data_table_cells_are_named_for_assistive_technology`.
- The CSV view's tests from T2320 (`tests::csv_table_view::*`) pass unchanged.

## Implementation notes

- `kiln/crates/kiln-ui/src/data_table.rs` holds the grid moved out of
  `csv_table_view.rs`: `uniform_list` rows, widths, clipping and tooltips,
  the pinned header and arrow, the keys, the AccessKit nodes and the
  horizontal reveal. The CSV view keeps its toolbar, filter, header toggle,
  sort (now by kiln-ui's `SortState`, its own `Order` gone), reading and
  back-to-text, and implements `TableModel` as `CsvRows` over its sheet and
  shown rows. It draws no rows of its own.
- Reused: `RowState::colors` (the focused cell's tint), `nav_key` and
  `page_rows` (row keys, as `Tree` does), `scroll_area::scrollbar`,
  `Button` for the column headers (F6: in the tab order, Enter/Space
  click), `tooltip_text`, `clipboard::write_text` (F10), `node`/`node_with`.
- API beyond the spec's sketch, all provided methods or small setters:
  `TableModel::row_labels_heading` (gives the gutter its heading and turns
  it on), `text_width` (a host's display widths: the CSV view passes
  `csv_records::display_width`, fixing F5's measuring; kiln-ui has no
  unicode-width, so the default counts graphemes), `accessible_name`;
  `DataTable::{set_model, model_mut, model_changed}` (as `Tree`'s),
  `set_focused_cell` (the CSV view keeps focus on a record across a sort),
  `set_look`/`TableLook` (font, row height, colours: the CSV view's are its
  editor theme's). Ids a test finds start with the id given to `new`, so the
  CSV view's `csv-table-header-<n>` and `csv-table-cell-<row>-<column>`
  selectors are unchanged.
- Widths: the first 2,000 rows (and the last row's label) up front, rows
  as they're drawn, growing only, until `set_model` (a new sheet or header
  toggle in the CSV view). For the CSV fixtures the widths are T2320's
  (the gutter is still max(2, digits) + 2 advances).
- Carried findings fixed: F1 (the field's range is carried from the
  sheet's version to the buffer's now with `map_offset`/`survives`, at the
  deferred jump), F2 (the pinned header is a `UniformListDecoration`, so
  it's laid out from the list's own clamped scroll offset), F3 (`Number`:
  exact decimal compare), F4 (the read identity is (version, separator); a
  separator change rereads at once and drops a pending read), F5 (CSV
  widths via `display_width`; clipping between graphemes), F6, F7
  (`model_changed` clamps the focused column), F8 (clipped headers get a
  tooltip), F10.
- F9 not fixed, out of scope: `grouped` at
  `crates/fe-workbench/src/csv_table_view.rs:887` copies
  `outline_panel.rs:536` (`thousands`), `todo_picker.rs:701` (`group`) and
  `buffer_lines_picker.rs:449` (`group`, `u32`). A follow-up should keep
  one in fe-workbench (or kiln-l10n, for locale grouping) and use it from
  all four.
- Test helpers: the new gpui tests in `csv_table_view.rs`'s unit module
  have their own `opened`/`settle`/`type_at`, because the ones in
  `src/tests/csv_table_view.rs` and `src/tests/reassigned_underline.rs`
  (`open`, `settle`, `write`) are private to `crate::tests` and outside
  this card's scope. A follow-up could make those `pub(crate)` and share
  them.
- `docs/components.md` doesn't list `DataTable` yet (outside scope); a
  follow-up should add its row.
