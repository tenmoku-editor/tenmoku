---
task_uid: "01ma0pb0ny2t2zb53f0qs8c78z"
task: "T2543"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::csv_table_in_place::a_csv_tab_has_the_table_buttons passes: a.csv and b.tsv tabs draw csv-toggle (Icon::Table) and csv-side (Icon::PanelRightOpen) before tab-list, split-right and pane-menu; a.txt draws only those three; a README.md tab keeps its Markdown buttons"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::csv_table_in_place::the_toggle_swaps_the_editor_for_its_table_and_back passes: the button and csv.toggle_table (from the editor and from the table) show a focused CsvTableView of the editor in its tab (still titled a.csv, one tab) and back to the editor, text and dirty state unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::csv_table_in_place::the_table_keeps_its_tab_and_saves, tests::csv_table_in_place::a_place_in_the_text_shows_the_text and tests::csv_table_in_place::enter_on_a_cell_shows_its_field_in_the_text pass"
    required: true
    manual: false
  - id: "C4"
    text: "markdown_preview_buttons_tests::*, tests::csv_table::* and tests::csv_table_view::* pass unchanged; the in-place slot is one enum shared by the Markdown preview and the CSV table (in_place.rs), not a second registry"
    required: true
    manual: false
  - id: "C5"
    text: "command_catalog_tests lists csv.toggle_table; csv.toggle_table_mode is titled CSV: Toggle Aligned Columns; cargo nextest run -p fastedit --test user_docs_fresh passes"
    required: true
    manual: false
  - id: "C6"
    text: "cargo nextest run -p fe-workbench passes"
    required: true
    manual: false
---

# CSV and TSV table in the tab: Show Table and Show Text buttons at the tab bar's end swap a csv or tsv editor for its table view in place, as the Markdown preview buttons do, with CSV: Toggle Table (CSV table 1)

# CSV and TSV table in the tab: Show Table and Show Text buttons swap the editor for its table view in place, as the Markdown preview buttons do

User request (2026-12-16): "Let's add an icon toggle for text and table mode
for CSV/TSV like we have for markdown. Let's default to table mode. Let's also
support editing in table mode."

Card 1 of 4. This card adds the toggle and shows the existing table view
(T2320's `CsvTableView`, drawn with T2407's `DataTable`) in the editor's place,
read-only. Card 2 makes the table the default when a file opens; card 3 adds
cell editing to kiln-ui's `DataTable`; card 4 writes CSV cell edits back into
the text.

## What's there (reuse it, don't build a parallel toggle)

- Markdown's in-place toggle (T1007, `c7366214a`, with its follow-ups
  `5f90568b1` and `9d4ccac3f`):
  - `crates/fe-workbench/src/pane.rs`: `Tab::preview`
    (`Option<Entity<MarkdownPreview>>`), `Pane::show_in_place`,
    `Pane::markdown_shown` / `MarkdownShown`, `Pane::tab_row` (the
    `markdown-toggle` and `markdown-side` buttons, before `tab-list`,
    `split-right` and `pane-menu`), `PaneView::shown_item` and `activated`
    (focus to the view in place), the render branch that wraps the view in
    place in `MARKDOWN_PREVIEW_CONTEXT` and forwards Save (`SaveKeys`), and the
    close path that drops it (around line 1703).
  - `crates/fe-workbench/src/markdown_preview.rs`: the `InPlace` global with
    `in_place` / `set_in_place`, which keeps the view with its editor as the
    tab moves between panes, and `Workbench::toggle_markdown_preview`.
  - `crates/fe-workbench/src/workbench_commands.rs`: `markdown.toggle_preview`
    with context `editor || markdown_preview`, run through `in_context`.
  - Other readers of `Tab::preview`: `open_at.rs` (a place in the text shows
    the text), `peek.rs`, `workbench.rs` (`shown_preview` for focus).
- The CSV table view, `crates/fe-workbench/src/csv_table_view.rs`: today only
  a separate pane item opened to the side (`csv.show_table_to_side`), with its
  back-to-text on double-click or Enter. `csv_table::Kind::of` says whether an
  editor is csv or tsv.

## Change

1. **One in-place slot for both views.** Generalise the in-place slot so a
   tab's editor can show either its Markdown preview or its CSV table view in
   its place: an enum (e.g. `InPlaceView::{Markdown(Entity<MarkdownPreview>),
   Table(Entity<CsvTableView>)}`) held by `Tab` and by the registry that
   `markdown_preview.rs` has now. Move that registry and `set_in_place` /
   `in_place` to a new `crates/fe-workbench/src/in_place.rs` (declared in
   `lib.rs`) rather than writing a second registry for tables.
   `Pane::show_in_place`, `shown_item`, `activated`, `focus_target`, the
   close path, `open_at.rs`, `peek.rs` and `workbench.rs` work on the enum.
   Markdown behaves exactly as it does today.
2. **The table in place.** `CsvTableView` gets a constructor for the
   in-place case: its source is the tab's editor. It is never a pane item of
   its own there, so the tab's title, dirty mark, saves, closes and saved
   layouts stay the editor's, as for the Markdown preview. The pane wraps it
   in a new `csv_table` key context and forwards Save to the editor the way
   it does for the preview (reuse `SaveKeys`). In place, a double-click or
   Enter on a cell shows the text with that field selected, as the side
   view's back-to-text selects it. Showing the text with the button or command
   also selects the focused cell's field, scrolled into view.
3. **Buttons.** For a csv or tsv editor's tab, `Pane::tab_row` draws, before
   `tab-list`:
   - `csv-toggle`: `Icon::Table`, titled "Show Table" while the text shows, and
     `Icon::Code`, titled "Show Text" while the table shows;
   - `csv-side`: `Icon::PanelRightOpen`, "Open Table to the Side", while the
     text shows. It runs `csv.show_table_to_side`.

   Generalise `MarkdownShown` (e.g. to a `Shown::{Source, Rendered}` that also
   says which kind of view it is), so both file types share one button path
   and one `drawn_actions` record. Don't add a second one.
4. **Command.** `csv.toggle_table`, "CSV: Toggle Table", in
   `workbench_commands.rs` next to `markdown.toggle_preview`, with context
   `(editor && csv) || csv_table`, through `in_context` as the Markdown one
   runs. In any other editor it does nothing, logging why, as
   `toggle_markdown_preview` does.
5. **Naming.** T2319's `csv.toggle_table_mode` lines the columns up in the
   text. Next to "CSV: Toggle Table" its title "CSV: Toggle Table Mode" reads
   as the same thing. Retitle it "CSV: Toggle Aligned Columns" in
   `commands.ftl`. Keep its ID, so key bindings keep working.
6. Strings: button titles in `l10n/en-US/pane.ftl` next to
   `workbench-pane-open-preview`, the command title in `commands.ftl`. Any
   debug selector uses `verbatim!` (the l10n lint flags `format!` selectors).

## Not in this card

- Opening csv/tsv files as a table by default: card 2.
- Editing cells: cards 3 and 4. In this card the table in place is the
  read-only view T2320 built.
- The side view (`csv.show_table_to_side`) is unchanged.

## Tests

New file `crates/fe-workbench/src/tests/csv_table_in_place.rs`, declared in
`src/tests/mod.rs`. Where a helper you need already exists in
`markdown_preview_buttons_tests.rs` (`opened`, `open_file`, focus and click
helpers), make it `pub(crate)` there and use it. Don't copy it.

- `a_csv_tab_has_the_table_buttons`: `a.csv` and `b.tsv` tabs draw
  `("csv-toggle", Icon::Table)`, `("csv-side", Icon::PanelRightOpen)` and then
  the standard three. An `a.txt` tab draws only the standard three, and a
  `README.md` tab still draws its Markdown buttons.
- `the_toggle_swaps_the_editor_for_its_table_and_back`: clicking
  `csv-toggle` shows a `CsvTableView` of that editor in the tab, focused, with
  the button now `("csv-toggle", Icon::Code)`. The tab is still titled
  `a.csv`, with one tab in the pane. Clicking again shows the editor focused,
  its text and dirty state unchanged. `csv.toggle_table` does the same from
  the editor and from the table.
- `the_table_keeps_its_tab_and_saves`: with the table shown, switching to
  another tab and back still shows the table. Moving the tab to another pane
  keeps it. After the text is edited and the table shown, cmd-S (ctrl-S)
  saves the file.
- `a_place_in_the_text_shows_the_text`: opening `a.csv` at line 3, column 2
  while its table shows brings back the text with the caret there.
- `enter_on_a_cell_shows_its_field_in_the_text`: Enter on row 2's second
  cell shows the text with that field selected.

`markdown_preview_buttons_tests::*`, `tests::csv_table::*` and
`tests::csv_table_view::*` pass unchanged. `command_catalog_tests.rs` lists
`csv.toggle_table` among `CSV_COMMANDS`, and
`docs/user/src/reference/commands.md` is regenerated
(`cargo nextest run -p fastedit --test user_docs_fresh` passes).

## Precedent

T1007 (`c7366214a`, then `5f90568b1` and `9d4ccac3f`) for the buttons and the
in-place slot. T2319 (`07de8dc37`) for a csv command, its catalogue entry and
`commands.md`.

## Implementation notes

- **One slot.** `crates/fe-workbench/src/in_place.rs` holds `InPlaceView::{Markdown, Table}`,
  the registry moved from `markdown_preview.rs` (`in_place` / `set_in_place`) and the palette's
  in-place Save (`palette_commands`, now with context `markdown_preview || csv_table`).
  `markdown_preview.rs` keeps a `#[cfg(test)]` re-export of `in_place` for
  `chat_apply_tests.rs:747`, which reads it there. `Tab` holds `in_place: Option<InPlaceView>`;
  `Tab::preview()` still returns the Markdown preview only (so Markdown's tests and
  `open_preview_link` are unchanged), with `Tab::in_place()` and `Tab::table()` beside it.
  `Pane::shown_preview` now returns the `InPlaceView` (its callers only take its focus handle or
  check `is_some`).
- **Buttons.** `MarkdownShown` became `Shown::{Source(InPlaceKind), Rendered(InPlaceKind)}`;
  `in_place_buttons` (pane.rs) gives both kinds' toggle and side button, drawn and recorded in
  `drawn_actions` through one path. `dispatch_in` now takes a `ContextFrame`, because the csv
  buttons invoke in `editor` with the `csv` flag (`(editor && csv) || csv_table` would not hold
  in a bare `editor` frame).
- **Reused:** `Workbench::new_csv_table` is the in-place constructor too (source = the tab's
  editor); `reveal_csv_field` shows the text first when the source's tab shows its table, so the
  in-place Enter/double-click and the side view's both go through it; `carried` maps the focused
  cell's field (`CsvTableView::focused_field`, sharing `field` with `go_to_text`) for the
  toggle back. `SaveKeys` and the in-place render branch serve both views. The new tests use
  `markdown_preview_buttons_tests.rs`'s helpers (made `pub(crate)`, the module too) and
  `tests::reassigned_underline::settle`.
- **Scope addition:** `crates/fe-workbench/src/csv_table.rs`: `FLAG` (the `csv` key context
  flag) made `pub(crate)` for the button's frame, rather than a second `"csv"` constant.
