---
task_uid: "01ma0pb5aeanv221v97bpbn4ec"
task: "T2545"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui tests data_table_edit_starts_from_enter_f2_typing_and_double_click and data_table_edit_commits_and_moves pass: Enter commits and moves down, Tab right, shift-Tab left, a click elsewhere commits, each sending CellEdited { row, column, text }"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-ui tests data_table_edit_escape_cancels and data_table_edit_unchanged_text_sends_nothing pass"
    required: true
    manual: false
  - id: "C3"
    text: "kiln-ui tests data_table_read_only_cells_activate_as_before and data_table_edit_field_is_named_for_assistive_technology pass; the existing data_table_* tests pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests tests::csv_table_view::* and the query results tests pass unchanged; csv_table_view.rs and query_results_view.rs change only by an arm for CellEdited; the cell editor is kiln-ui's TextField"
    required: true
    manual: false
  - id: "C5"
    text: "cargo clippy --workspace and cargo nextest run -p kiln-ui in kiln/ pass"
    required: true
    manual: false
---

# kiln-ui DataTable: cells edited in place (Enter, F2, typing or a double-click; Enter and Tab commit and move, Escape cancels), opt-in per cell through TableModel::editable, sending CellEdited (CSV table 3)

# kiln-ui DataTable: cells edited in place, opt-in per cell through TableModel::editable

User request (2026-12-16): "... Let's also support editing in table mode" (for
CSV and TSV, in the table shown in the file's tab).

Card 3 of 4. It is independent of cards 1 and 2 and can run alongside them.
The table is kiln-ui's `DataTable` (T2407,
`kiln/crates/kiln-ui/src/data_table.rs`), shared by the CSV table view and
the query results view. Editing belongs in the widget, not in a CSV-only grid.
This card adds it, off unless a model allows it, so both current users
behave as they do now. Card 4 writes CSV edits back into the text.

## Change

`TableModel` gains provided methods:

```rust
/// Whether the cell at `row`, `column` can be edited. None can by default.
fn editable(&self, _row: usize, _column: usize) -> bool { false }
/// The text an edit of the cell starts from: its cell's text by default.
fn edit_text(&self, row: usize, column: usize) -> SharedString { self.cell(row, column).text }
```

`DataTableEvent` gains `CellEdited { row: usize, column: usize, text:
SharedString }`.

On an editable focused cell:

- **Start.** Enter, F2 or a double-click opens an editor over the cell, with
  `edit_text` in it, all selected (Enter and F2) or with the caret at the
  click. Typing a printable character opens it with that character replacing
  the text. On these cells Enter and double-click no longer send
  `CellActivated`. A cell that isn't editable sends `CellActivated` as now,
  and F2 and typing do nothing there.
- **The editor** is kiln-ui's `TextField` (`text_field.rs`), drawn in the
  cell's bounds in the table's font, and wider than the column if its text
  needs it. Don't write a new input. It is single-line: a pasted line break
  is kept out, as `TextField` does.
- **Commit and move.** Enter commits and focuses the cell below. Tab commits
  and moves right, and shift-Tab moves left, wrapping to the next or previous
  row at the row's end. Focus leaving the field commits, as a click on
  another cell does. A commit sends `CellEdited` only when the text differs
  from `edit_text`. Take Tab and shift-Tab in the table's handler before
  focus traversal sees them.
- **Cancel.** Escape closes the editor, sends nothing, and gives focus back to
  the table on the same cell.
- Scrolling doesn't end an edit. The field draws while its row is in view.
- The host applies the edit and changes its model: the table keeps no copy of
  the value.
- **Assistive technology.** The open editor is a text field named "<header>,
  row <label>", inside the cell's node. Cells that can be edited say so in
  their a11y node (AccessKit's editable or read-only state, as fits).
- Strings go in `kiln/crates/kiln-ui/l10n/en-US/kiln-ui.ftl`.

`crates/fe-workbench/src/csv_table_view.rs` and
`crates/fe-workbench/src/query_results_view.rs` match `DataTableEvent`
exhaustively. Give each an arm for `CellEdited` that does nothing, and change
nothing else there.

Add `DataTable` to `docs/components.md` (UI table): "A virtualised grid of a
`TableModel`, sortable headers, cell focus, copy and in-place cell editing".

## Tests

New file `kiln/crates/kiln-ui/src/tests/data_table_editing.rs`, declared in
`src/tests/mod.rs`. Use the stand-in model and draw and press helpers in
`src/tests/data_table.rs` (make them `pub(super)` there). Don't copy them. Its
model makes column 1 editable. In tests, GPUI clicks a focused button on
Enter's key-up, so send the `KeyUpEvent` too.

- `data_table_edit_starts_from_enter_f2_typing_and_double_click`.
- `data_table_edit_commits_and_moves`: Enter sends `CellEdited { row: 2,
  column: 1, .. }` and focuses row 3. Tab moves right and shift-Tab left.
  Clicking another cell commits.
- `data_table_edit_escape_cancels`: Escape sends nothing and the table is
  focused on the same cell.
- `data_table_edit_unchanged_text_sends_nothing`.
- `data_table_read_only_cells_activate_as_before`: Enter on column 0 sends
  `CellActivated`, and F2 and typing there do nothing.
- `data_table_edit_field_is_named_for_assistive_technology`.

The existing `kiln-ui` `data_table_*` tests, `fe-workbench`
`tests::csv_table_view::*` and the query results tests pass unchanged.
kiln is its own workspace: run `cargo clippy --workspace` and
`cargo nextest run -p kiln-ui` in `kiln/`.

## Precedent

T2407 (`913c12cea`): the widget, its test file, the l10n catalogue and its two
users.

## Implementation notes

- **Reused:** kiln-ui's `TextField` is the editor (its `name`, `text`,
  `set_font_size`, `set_selection`, `set_value`, `Submitted`/`Changed`
  events), unchanged; `DataTable`'s own `focus_cell`, `scroll_to` and column
  geometry (`column_offset`, now shared with `reveal_column`). The stand-in
  model, host and helpers of `tests/data_table.rs` are `pub(super)` and used
  by `tests/data_table_editing.rs`; the model gained `editable` (a column)
  and `wide_from`.
- **Keys.** In gpui-pre 0.3.9 key bindings run before key listeners, so in
  the open field Enter reaches the field's `Submit` (the table commits on
  `TextFieldEvent::Submitted`); the table's key listener takes Enter too
  where `Submit` isn't bound, Tab, shift-Tab and Escape. Keys pass to an
  input method while it composes.
- **Drawing.** The field is an absolutely placed child of its cell (so its
  a11y node is inside the cell's), vertically centred, as wide as its text
  wants but no further right than the rows show from the cell's scrolled
  position, left of the overlay scrollbar (review r1 F1), so TextField's
  own scrolling keeps the caret in view. The cells to its right that it
  covers draw no text (it would paint over the field) but keep their
  click handler, which passes over clicks inside the field's reach, so a
  click on a cell's uncovered part commits and focuses it (r1 F2). A
  deferred overlay would paint on top, but its a11y node would leave the
  cell (gpui builds the a11y tree during prepaint, and deferred prepaint
  runs last). The field's wrapper stops the mouse-down so the table
  doesn't take focus back. A click elsewhere commits before the focus
  moves, so `CellEdited` comes before `FocusMoved`. The caret of a
  double-click is placed by shaping the edit text in the table's font at
  the cell's text inset (`CELL_PADDING`).
- **Scrolling.** A field whose row is scrolled away is drawn unseen (zero
  size) in the first drawn row, so the focus stays in it even where a
  focus-lost handler (kiln's focus keeper) would move it;
  `data_table_edit_survives_scrolling` covers that with such a handler.
  Its blur handler commits only when focus has really left the field.
- **A11y.** AccessKit has no editable flag, and accesskit_consumer 0.38
  leaves `Role::Cell` out of `is_read_only_supported` (r1 F3), so a cell
  that can be edited is described "editable" (`kiln-ui-data-table-editable`,
  read after its name) and takes a screen reader's press (`Action::Click`,
  registered through kiln-ui's `on_action`) by opening its editor, all
  selected. A read-only cell keeps GPUI's own click, which focuses it.
  `data_table_edit_field_is_named_for_assistive_technology` checks the
  recorded descriptions, loads such a cell in accesskit_consumer as an
  adapter does, and performs the press. The field is a `TextInput` named
  "<header>, row <label>" (`kiln-ui-data-table-cell-editor`).
- **Review r1 tests:** `data_table_edit_field_stays_in_view_at_the_right_edge`
  (F1, a column scrolled into view in a 200-pixel table) and
  `data_table_edit_click_beside_the_field_commits` (F2).
- **Unchanged text.** A commit compares the field's text with the field's
  text as the edit began (the edit text on one line), so an untouched edit
  of a cell with a line break sends nothing rather than a flattened copy.
- **Carried T2407 findings.**
  - F1 fixed: widths grown while drawing notify in a deferred effect, after
    the frame, so a corrective frame follows;
    `data_table_widths_grown_while_drawing_draw_again` (fails with the old
    `cx.notify()`).
  - F4 partly fixed: `draw` and `press` are shared in `tests/mod.rs` for the
    two DataTable test files. Left: `kiln/crates/kiln-ui/src/tests/tree.rs:91`
    `draw` and `:116` `press` (out of scope) could use them, and
    `crates/fe-workbench/src/csv_table_view.rs:1136` could use
    `fe_test_support::draw_then_park` (C4 allows only the `CellEdited` arm
    there).
  - F3 not fixed: making `scroll_to` notify needs a `Context` parameter,
    and its caller `crates/fe-workbench/src/tests/query_results_view.rs:36`
    is out of scope and must pass unchanged (C4). Follow-up: change the
    signature with that caller.
  - F2 not fixed: display widths need `unicode-width` (already a workspace
    dependency) added to `kiln/crates/kiln-ui/Cargo.toml`, out of scope.
    Follow-up: add it and use it in `TableModel::text_width`'s default.
