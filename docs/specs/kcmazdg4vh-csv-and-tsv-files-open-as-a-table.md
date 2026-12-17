---
task_uid: "01ma0pb2pqmrh3x3kcmazdg4vh"
task: "T2544"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-config test open_csv_as_table_defaults_on_and_parses passes: on by default; user and project settings turn it off and on"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::csv_opens_as_table::a_csv_file_opens_as_its_table passes: a.csv and b.tsv open with their table shown in the tab, focused; a.txt and README.md open as text"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::csv_opens_as_table::the_setting_off_opens_text, tests::csv_opens_as_table::an_open_at_a_place_opens_text and tests::csv_opens_as_table::a_file_over_ten_megabytes_opens_as_text pass"
    required: true
    manual: false
  - id: "C4"
    text: "tests::csv_table::*, tests::csv_table_view::*, tests::csv_table_in_place::* and command_catalog_tests pass, changed only in their setup (setting off or text shown), their assertions unchanged"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench, cargo nextest run -p fe-config and cargo nextest run -p fastedit --test user_docs_fresh pass"
    required: true
    manual: false
---

# CSV and TSV files open as a table: setting editor.open_csv_as_table (on by default); an open at a place, a file over 10 MB or the setting off opens the text (CSV table 2)

# CSV and TSV files open as a table: setting editor.open_csv_as_table, on by default

User request (2026-12-16): "Let's add an icon toggle for text and table mode
for CSV/TSV like we have for markdown. Let's default to table mode. Let's also
support editing in table mode."

Card 2 of 4. Depends on card 1, which shows a csv or tsv editor's table view in
its tab's place (`Pane::show_in_place` with the table) and adds
`csv.toggle_table`. This card makes the table what a csv or tsv file opens to.

## Change

- **Setting.** `editor.open_csv_as_table`, a bool, `true` by default: "CSV and
  TSV files open as a table. Off, they open as text." Add it the way T2207
  added `editor.rainbow_variables` (`d28598564`): `EditorSettings` in
  `crates/fe-config/src/settings.rs`, `settings-template.toml`,
  `settings.schema.json`, the `settings.ftl` / `settings-template.ftl`
  entries, the qps-ploc fixture, the workbench's settings label
  (`crates/fe-workbench/l10n/en-US/settings.ftl`), and
  `docs/user/src/reference/settings.md` regenerated. The pane already holds
  `EditorSettings` (`Pane::settings`, refreshed on a settings change), so no
  workbench plumbing is needed.
- **Opening.** When a csv or tsv file (`csv_table::Kind::of`) lands in a new
  tab of a pane, as an editor, and the setting is on, the pane shows its table
  in place (card 1's path) before the first frame, focused if the tab is. The
  same applies to tabs that a restored layout or last-quit restore reopens:
  the in-place view isn't saved, so they follow the setting.
- **Text instead, when:**
  - the open reveals a place (`Pane::open_at` with a `Reveal`: search
    results, Problems, go to definition, `tenmoku a.csv:12`). The text shows
    with the place revealed, as `open_at.rs` already does for a view in place;
  - the file is over `csv_table::MAX_BYTES` (10 MB). Files too large to edit
    open in the `FileViewer` as today, with no buttons;
  - the setting is off;
  - the editor is untitled, or its language was changed to csv or tsv after
    it opened.

  A tab already open keeps what it shows when the setting changes.
- A table over `MAX_RECORDS` shows its first 50,000 records with T2320's note,
  as it does today.
- Remote windows behave the same: the table reads the editor's buffer, local
  or remote.

## Existing tests

`tests::csv_table::*`, `tests::csv_table_view::*` and
`command_catalog_tests::the_csv_command_is_cataloged_and_listed_in_csv_editors`
open `a.csv` and expect the editor focused and drawn. Keep them testing what
they test: in their setup only, turn the setting off or show the text. Don't
weaken their assertions.

## Tests

- New `crates/fe-config/tests/open_csv_as_table_setting.rs`:
  `open_csv_as_table_defaults_on_and_parses`, which checks that it is on by
  default and that user and project settings turn it off and on (as
  `rainbow_variables_setting.rs` does).
- New `crates/fe-workbench/src/tests/csv_opens_as_table.rs`, declared in
  `src/tests/mod.rs`:
  - `a_csv_file_opens_as_its_table`: opening `a.csv` shows its table in the
    tab, focused, with the `csv-toggle` button showing `Icon::Code`. `b.tsv`
    does the same. `a.txt` and `README.md` open as text.
  - `the_setting_off_opens_text`: with `open_csv_as_table = false` in the
    user's settings, `a.csv` opens as text. Turning the setting on again
    doesn't change the open tab, and the next csv file opened opens as a table.
  - `an_open_at_a_place_opens_text`: `Pane::open_at` of `a.csv` at row 3 shows
    the text with the caret on row 3.
  - `a_file_over_ten_megabytes_opens_as_text`.

`cargo nextest run -p fe-workbench`, `cargo nextest run -p fe-config` and
`cargo nextest run -p fastedit --test user_docs_fresh` pass.

## Precedent

T2207 (`d28598564`) for an `[editor]` bool setting and its docs. Card 1 for the
in-place path.

## Implementation notes

The setting and the opening are done. `csv_table_view::new_table` is the one
table constructor, used by `new_csv_table` and by `Pane::open_tables`, which
shows the table through `in_place::set_in_place`. The tests reuse
`opened`, `pane`, `icon` and the other helpers of
`markdown_preview_buttons_tests.rs`.

- `open_tables` settles each editor once, so a tab keeps what it shows as it
  moves or the setting changes. It runs as a file lands, and on the pane's
  render for tabs that arrive without a window (restored layouts).
- `new_editor` loads the built-in csv or tsv grammar before making a csv or
  tsv editor. Loaded in the background, the table would come after a place
  from `tenmoku a.csv:12` and cover it.
- A split of a csv editor showing its text makes a new tab, so it opens as a
  table.

Left: `crates/fe-workbench/src/tests/csv_table_in_place.rs` (card 1's tests)
is out of scope, and its 5 tests fail because `a.csv` now opens as a table.
They need the setting off before their files open (`set_open_as_table` in
`tests/csv_opens_as_table.rs`), with assertions unchanged.
