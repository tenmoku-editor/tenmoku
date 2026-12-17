---
task_uid: "01ma0pb7m680fe15tkbc9ycr9t"
task: "T2546"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::csv_records_quote::quote_round_trips_through_records passes"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::csv_table_editing::editing_a_cell_writes_its_field passes: F2, typing and Enter change only that field; the tab is dirty; one undo from the table restores the exact bytes, redo brings the edit back; saving writes the edit"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::csv_table_editing::values_are_quoted_as_needed, tests::csv_table_editing::a_cell_past_a_short_record_adds_its_separators and tests::csv_table_editing::sorted_and_filtered_rows_edit_their_own_record pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests tests::csv_table_editing::an_edit_after_the_text_changed_lands_on_its_field, tests::csv_table_editing::a_read_only_source_is_not_edited and tests::csv_table_editing::multi_line_fields_are_edited_in_the_text pass"
    required: true
    manual: false
  - id: "C5"
    text: "tests::csv_table_view::* pass unchanged (the side view stays read-only); cargo nextest run -p fe-workbench passes"
    required: true
    manual: false
---

# CSV and TSV table editing: a cell's edit writes its field into the text, quoted as needed (csv_records::quote), as one undo step through edit_and_reveal; undo and redo from the table; read-only sources and multi-line fields edited in the text (CSV table 4)

# CSV and TSV table editing: a cell's edit writes its field into the text, quoted as needed, as one undo step

User request (2026-12-16): "... Let's also support editing in table mode."

Card 4 of 4. It depends on card 2, where the table shows in the file's tab by
default (card 1's in-place view), and on card 3, which adds `DataTable` cell
editing (`TableModel::editable`, `DataTableEvent::CellEdited`). The text stays
the file: a cell edit is a text edit of that field's bytes, undone, saved and
marked dirty as any typing is.

## Change

In `crates/fe-workbench/src/csv_table_view.rs`, for the view shown in place
(card 1's constructor). The side view (`csv.show_table_to_side`) stays
read-only, as T2320 specifies.

- **What can be edited.** `CsvRows::editable` is true for a shown record's
  cell when the source editor isn't read-only
  (`EditorView::is_read_only`), and the cell's value has no line break (a
  single-line field can't hold one). Cells past a short record's last field
  can be edited too. Over `MAX_RECORDS`, only the records shown can be
  edited. With First Row Is Header on, the header is the pinned header, whose
  click sorts, so it isn't edited in the grid. Turn the checkbox off to edit
  it, or edit the text. A read-only source shows "Read-only" in the toolbar.
  Enter and a double-click there show the field in the text, as in card 1.
- **Writing a field.** On `CellEdited { row, column, text }`, map the row to
  its record through the sort and filter (`rows`). Find that field's bytes in
  the text now with `carried` (the function the double-click already uses),
  from the version the sheet was read at. If edits since have removed the
  field, refuse the edit with a status message ("The field changed in the
  text; edit it again"). Otherwise:
  - The value is quoted by a new `csv_records::quote(value, separator,
    was_quoted) -> Cow<str>`, the inverse of `unquote`. It quotes when the
    value holds the separator, a quote, a CR or an LF, or when the field was
    quoted before, and doubles each quote inside. Otherwise it writes the
    value as it is. TSV quotes the same way, because `records` reads quotes in
    tsv too.
  - A cell past the record's last field appends the separators it needs and
    the value at the record's end, before its line ending.
  - The edit goes through `EditorView::edit_and_reveal` as one replacement: one
    user transaction, `Origin::User`, recorded before the model catches up
    (`note_edits_since`). It doesn't check read-only itself, so check
    `is_read_only` first. Don't write to the buffer directly.
  - Then read the sheet again at once, with no 150 ms wait. Sort and filter
    apply as before, and the focused cell follows the edited record. If the
    filter now hides it, focus goes to the row now in its place.
- **Undo and redo from the table.** In the pane's `csv_table` wrapper (card
  1), the keys that run `editor.undo` and `editor.redo` in the editor run them
  on the source, as Save is forwarded now. Extend `SaveKeys` in `pane.rs` to
  match those commands rather than adding a second matcher. Undo after a cell
  edit restores the file's exact bytes, and the table follows on its next
  read.
- Large files: editing a 50,000-record table re-reads it on the background
  executor, as edits in the text already do. The main thread doesn't parse.
- Strings ("Read-only", the refusal) go in `l10n/en-US/csv.ftl`.

## Not in this card (a later card)

Adding, deleting and moving rows and columns (Insert Row Above/Below, Delete
Row, Insert/Delete Column, from a context menu and keys). Each is a
multi-record text edit with its own rules for ragged records and for the
header. File that as its own card once this lands.

## Tests

- New `crates/fe-workbench/src/tests/csv_records_quote.rs`, declared in
  `src/tests/mod.rs`: `quote_round_trips_through_records`. For plain, empty,
  comma, quote, tab, CR/LF and already-quoted values, csv and tsv,
  `records(quote(v))` then `unquote` gives `v` back, and plain values aren't
  quoted.
- New `crates/fe-workbench/src/tests/csv_table_editing.rs`, declared in
  `src/tests/mod.rs`, with `people.csv` (a header and 5 records) opening as
  its table (card 2):
  - `editing_a_cell_writes_its_field`: F2 on row 2's `name`, typing `Zoë` and
    Enter changes that field only. The tab is dirty and focus is on row 3.
    One cmd-Z (ctrl-Z) from the table restores the file's exact bytes, and
    redo brings the edit back. Saving writes the edited bytes.
  - `values_are_quoted_as_needed`: `a,b` is written `"a,b"`, `say "hi"` is
    written `"say ""hi"""`, and a field that was quoted stays quoted. In a
    `.tsv`, a value holding a tab is quoted.
  - `a_cell_past_a_short_record_adds_its_separators`: in
    `a,b,c\n1\n`, editing row 1's third cell gives `1,,x`.
  - `sorted_and_filtered_rows_edit_their_own_record`: sorted descending and
    filtered, editing the first shown row changes that record's line in the
    file.
  - `an_edit_after_the_text_changed_lands_on_its_field`: text typed into
    another record in a split of the same editor, after the table was read,
    doesn't move the edit. Deleting the field's record there refuses the edit
    with the message.
  - `a_read_only_source_is_not_edited`: with `set_read_only(true)`, F2 and
    typing leave the text alone, and the toolbar says "Read-only".
  - `multi_line_fields_are_edited_in_the_text`: a quoted field with a line
    break isn't editable. Enter on it shows the text with that field
    selected.
- `tests::csv_table_view::*` (the side view) and `tests::csv_table_in_place::*`
  (card 1) pass unchanged, except card 1's
  `enter_on_a_cell_shows_its_field_in_the_text`, which now applies only to
  cells that can't be edited. Change it to use one.

`cargo nextest run -p fe-workbench` passes.

## Precedent

T2320 (`8a71ac5ef`) and T2407 (`913c12cea`) for `csv_table_view.rs`, `csv.ftl`
and their tests. T1007's follow-up (`9d4ccac3f`) for forwarding keys from a
view in place to its editor. `EditorView::edit_and_reveal`'s users
(`spell_commands.rs`, `inlay_hints.rs`) for a host edit as one user
transaction.

## Implementation notes

- **Reused.** kiln-ui `DataTable`'s cell editing (`TableModel::editable`,
  `DataTableEvent::CellEdited`, T2545) as it is; `EditorView::edit_and_reveal`
  for the write; the view's `carried` (now over `carried_in(model, ..)`, so the
  plan reads the model `edit_and_reveal` hands it); `SaveKeys` in `pane.rs`,
  now `SaveKeys::runs(keystroke, commands)`, matching Save, and for a table
  Undo and Redo, with the one matcher; the status bar's `show_expiring` with
  `nav::SOURCE_SHOWN` for the refusal, as `nav::show_source` does; the
  `opened`/`pane`/`active_editor` helpers of `markdown_preview_buttons_tests.rs`
  for the new tests. `tests::run_command_in` now builds on a new
  `run_command_in_frames`, which `csv_table_in_place.rs`'s `toggle_in` uses
  instead of its copy (T2543 carried F1).
- **In place only.** `new_table` takes `in_place`: the pane's open-as-table and
  `csv.toggle_table` pass true, `csv.show_table_to_side` false. A split of a
  table view (`PaneItem::split`) is a side view, so read-only.
- **Undo and redo from the table** run on the source as `undo_tree_panel.rs`
  walks history from outside the editor: an empty `edit_and_reveal` ends any vim
  session, then `EditorModel::undo`/`redo`. fe-gpui's `run_command` is
  `pub(crate)`, out of scope. A read-only source refuses them. They're matched
  for a table only; the Markdown preview in place forwards Save alone, as
  before.
- **Where a field is written (review r1 F1, F3, F4).** `planned` works the edit
  out in the buffer's snapshot (not `model().text()`, which lags a split's
  edits). The sheet keeps each record's span, its line ending included. The
  span must survive the edits since the read and still start a line; the
  record is then read again from its span in the text now
  (`csv_records::records`). That must be one whole record ending at the span's
  end with its line ending, or at the text's end (review r2 F4: a deleted line
  ending merges it with the next), and the field carried to now must be its
  field `column`, else the edit is refused. A cell past the last
  field gets the separators the record needs now; if the record has since
  gained that cell, the edit is refused. The last record, with no line ending,
  takes what's typed after its end. `carried` also refuses an empty range whose
  text on both sides went (`BufferSnapshot::swallowed`), for Enter on an empty
  field.
- **A read while a cell is edited (review r1 F2, r2 F2).** `DataTable::set_model`
  drops an open edit and the rows may move, so a read lands through
  `CsvTableView::land`: shown at once only when the grid itself is focused.
  Otherwise the focus may be a cell's field just opened, which isn't in the
  frame drawn yet (where `contains_focused` looks), so the read is held and the
  view notified. Each render with a read held defers `held_drawn`, which runs
  just after that draw, against the frame just drawn: it holds the read while
  the focus is in the grid but not on it, else shows it (unless a newer read is
  on its way). Frame callbacks (`on_next_frame`) run before a frame's draw, and
  tests only run them by hand, hence the deferred check from render (the view
  isn't cached, so it renders on every draw of its window). kiln-ui's
  `DataTable` has no public "editing" query (out of scope), so a focused header
  button holds a read too, until it's left. A test draws at the end of every
  update, so the typed-edit test lands the read in the same update as the key
  through the `cfg(test)` `CsvTableView::read_now`.
- **Focus across reads (review r2 F6).** The focused cell's record is followed
  into a new sheet by where it starts, carried from the version shown to the
  read's snapshot (`Landed` keeps it), not by its index; the tests assert the
  focused cell after a split's edit and after a held read.
- **Focus after an edit.** The read after an edit keeps the focus on its
  record, as every read does; if the filter now hides that record, on its row
  (`refresh_keeping`). Enter's commit has already moved to the next row, so
  that row's record keeps it; Tab's stays on the edited record.
- **Test helpers.** `tests::reload_settings` is new, shared: many test files
  build a `SettingsEvent` by hand (`csv_opens_as_table.rs::set_open_as_table`,
  `spell_squiggles_tests.rs:185`, `todo_decorations_tests.rs:185`, others),
  which could use it; they're out of this card's scope. `csv_table_editing.rs` sends `CellEdited` itself
  (`send_edit`) for a value with a tab, which typing into the cell's one-line
  field can't give, and for a commit that reaches a source made read-only.
  The buffer's text is compared (`model().buffer().text()`): an edit in a split
  isn't in the source model's text until it catches up.
- **Carried T2544 F1 (restored tabs).** `Pane::open_tables` now loads a csv or
  tsv path's language at once (as `Pane::new_editor` preloads it) for an
  unsettled tab whose editor is still loading, and has it resolve its language
  again, so the table shows from the first frame. Both csv and tsv load, since a
  `.csv` file may be associated with tsv or the reverse; this is done once an
  editor (`Mark::Hurried`, beside `Mark::Settled` in the pane's `Marked`), and an
  editor still loading after waits for its language as before, never settled as
  text (review r1 F5). Tests: the association cases both ways, and a `.csv`
  associated with json staying text. Test: `csv_table_in_place::a_restored_csv_tab_shows_its_table_from_its_first_frame`
  (and the association tests, through `first_frame`) makes the editor as
  `EditorView::restore` does and draws its first frame at once (a real `restore_layout` under the test scheduler finishes the language
  load before the tab lands, so it passes without the fix). It fails without
  the fix. **Not done: files associated with csv or tsv through
  `files.associations`.** The pane can't tell such a file's language before it
  loads: the associations are `workbench_root.rs`'s `associated_language`
  (private) and fe-gpui's `associated_language` (`pub(crate)`), both out of
  scope. With `associated_language` made `pub(crate)` in `workbench_root.rs`,
  the same check in `open_tables` and `new_editor` would cover them.
- **Carried T2544 F2 (`opened` copy in `csv_table_in_place.rs`).** Not done:
  the fix extends `markdown_preview_buttons_tests.rs`'s `opened` with a setup
  callback, and that file isn't in this card's scope.
