---
task_uid: "01m9cd7r19gh2pjspvk156r3z4"
task: "T2440"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::ask_picker::a_question_lists_ranked_chunks_with_previews passes: 'where do we retry requests' lists retry_request first, its row label holding its name, path:row and its doc comment's first line"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::ask_picker::status_while_indexing_and_empty, ::enter_opens_at_the_chunk_and_back_returns and ::selection_previews_in_the_active_editor_only pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::ask_picker::question_mark_in_quick_open_hands_over and ::not_offered_in_a_remote_window pass"
    required: true
    manual: false
  - id: "C4"
    text: "The command catalogue and typed command id tests pass with search.ask_codebase, and docs/user/src/reference/commands.md matches gen_user_docs"
    required: true
    manual: false
---

# Ask the Codebase: type a question in a picker and get the code that answers it, ranked, each row with a preview line, and ? in quick open

# Ask the Codebase: type a question in a picker and get the code that answers it, ranked, each row with a preview line, and ? in quick open

Part 6 of 7 of Ask the Codebase (user request 2026-12-09: "type a
plain-language question ('where do we retry LSP requests?') in a palette and
get ranked code locations, symbol or chunk, with a preview"). This is the
user-visible card. **Search: Ask the Codebase…** opens a picker. Each
keystroke ranks the project's code chunks (card 05's `CodeSearch`) and
lists them in two-line rows: the name and place on the first line, a
preview line under it. Enter opens the chunk. `?` typed first in quick open
hands over to it, as `@` hands over to Go to Symbol.

## What the user sees

- Command `search.ask_codebase`, titled "Search: Ask the Codebase…" in
  `commands.ftl`. Its context is `!remote`: the index reads the local disk,
  and a remote window answers nothing (T2058's pattern). No default key
  (the keymap is crowded; the user can bind it), but `?` in quick open
  reaches it.
- Opening it starts the index (`code_search.start`). While the index
  builds, the status line says "Indexing… {n} files" and results come from
  what's indexed so far. When the index is capped (card 03), it says
  "Index limited to {n} files". When the query is empty, it says "Ask a
  question or type some words, such as: where do we retry requests".
- **Rows** (design-language "Dense two-line rows", 11 over 10, as
  `extensions_picker.rs:673` draws them):
  - line 1: the chunk kind's icon in its tint (`symbol_icon`,
    `symbol_tint`, `outline_panel.rs:510`, `:445`; a section gets the
    heading icon and a header chunk the file icon); then the name
    (`HighlightedLabel` with the matched query words highlighted, case
    ignored), or the file name for a header chunk; then the container,
    dimmed; then `path:row`, right-aligned and dimmed;
  - line 2: the preview. It is the doc comment's first line with the
    comment token stripped, or else the chunk's first non-blank code line,
    dimmed, cut to the row's width. Previews are read (card 05's
    `preview`) for the visible rows only, after the hits land. A row shows
    an empty second line until its preview arrives.
- **Queries** run as `SymbolsPicker`'s do: one at a time, the latest typed
  waiting, and a stale answer dropped (`nav_picker.rs:124-200`). An
  in-memory query takes milliseconds, so this is about the read lock, not
  latency.
- Moving the selection onto a row in the active editor's file previews it
  there (`RowPreview`, `buffer_lines_picker.rs:62`), as the TODO picker
  does. A row in another file previews nothing, since previewing would
  open it. Dismissing restores the scroll and the folds.
- Enter opens the file at the chunk's first row, at the name if it has one
  (`Workbench::open_document_at`, `open_at.rs:99`). This is a jump Back
  returns from, as the TODO picker's is.
- Each row's accessible label (`match_label`) is "name, path:row,
  container, preview".
- Restricted Mode: it works. Nothing of the project runs, as with the
  symbol index.

## Files

- `crates/fe-workbench/src/ask_picker.rs` (new): the delegate and the
  command handler
- `crates/fe-workbench/src/workbench_palettes.rs` (`Palette::Ask`, in
  `ALL`, its name "ask")
- `crates/fe-workbench/src/workbench.rs` (the picker entity, if it is
  kept rather than made per opening; the symbol picker's per-open pattern
  needs no field)
- `crates/fe-workbench/src/workbench_commands.rs` (`search.ask_codebase`)
- `crates/fe-workbench/src/quick_open.rs` (the `?` prefix, beside `@` at
  `:362`)
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `crates/fe-workbench/l10n/en-US/search.ftl` (the picker's strings)
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `docs/user/src/reference/commands.md` (regenerated with `cargo run -p
  fastedit --example gen_user_docs`)
- `crates/fe-workbench/src/tests/ask_picker.rs` (new)
- `crates/fe-workbench/src/tests/mod.rs`

## Precedent

T1414 "List the project's TODO comments in a picker" (`8eba240dd`): a
project-wide picker with background results, `RowPreview`, and open at
row. It touched `todo_commands.rs`, `todo_picker.rs`, `workbench.rs` and
`workbench_palettes.rs`. T1315 (`a6b2362df`) is the model for the quick
open prefix handover and the preview rules. Command-adding cards since
then also touch `commands.ftl`, `typed_command_ids_tests.rs`,
`command_catalog_tests.rs` and `commands.md` (e.g. `ba92dd0f9`).

## Reuse

- `CodeSearch::start`, `search` and `preview` (card 05). No index or file
  reading here.
- `RowPreview` (`buffer_lines_picker.rs:62`), `symbol_icon`/`symbol_tint`,
  `HighlightedLabel`, the extensions picker's two-line row, and
  `open_document_at`.
- `SymbolsPicker`'s one-query-at-a-time pattern. It now exists in
  `nav_picker.rs` and `quick_open.rs`, and this makes a third. The shared
  home (a helper in `kiln/crates/kiln-shell/src/picker.rs`) is outside this
  card. Write it here as plainly as possible and record the three copies,
  with file:line, in `## Implementation notes` for a follow-up.

## Tests

`crates/fe-workbench/src/tests/ask_picker.rs` (new), declared from
`src/tests/mod.rs`, on a temp root with a few Rust and markdown files:

- `a_question_lists_ranked_chunks_with_previews`: opening the command and
  typing "where do we retry requests" lists `retry_request` first. Its
  row's label has its name, `path:row` and its doc comment's first line as
  the preview.
- `status_while_indexing_and_empty`: with the build held (`build_gate`),
  the status says it's indexing; with no query, it shows the hint.
- `enter_opens_at_the_chunk_and_back_returns`: Enter opens the file with
  the caret at the name's row, and `nav.back` returns to where it was.
- `selection_previews_in_the_active_editor_only`: a row in the active
  editor's file scrolls it (as `todo_picker_tests.rs` checks), a row in
  another file opens nothing, and dismissing restores the scroll.
- `question_mark_in_quick_open_hands_over`: typing `?retry` in quick open
  shows this picker with "retry" as its query.
- `not_offered_in_a_remote_window`: the command's context excludes
  `remote`.
- `typed_command_ids_tests` and `command_catalog_tests` pass with the new
  command; `docs/user/src/reference/commands.md` matches `gen_user_docs`.

## Implementation notes

- Reused: `CodeSearch::start`/`search`/`preview` (no index or file reading
  of its own), `RowPreview` (`buffer_lines_picker.rs`, its module made
  `pub(crate)` in `workbench.rs` so `ask_picker.rs` can reach it),
  `symbol_icon`/`symbol_tint` (`Icon::Heading` for a section, `Icon::File`
  for a header), `HighlightedLabel`, `kiln_shell::picker::joined_label` for
  the accessible label, the extensions picker's 11-over-10 two-line row, and
  `Workbench::open_document_at`. The "Indexing… {n} files" and "No folder"
  status lines reuse `workbench-navigation-indexing` and
  `workbench-navigation-no-folder`.
- `Workbench::shown_palette` lost its `#[cfg(test)]`: the code index's
  `on_progress` (set in `workbench.rs` on `CodeSearch`'s `LiveIndex`) finds
  the open Ask picker through it to update the status and ask again.
- Quick open's `@` and `?` handovers share one `QuickOpen::hand_over`
  (`quick_open.rs:294`) rather than two copies of the deferred block. `?`
  is offered only in a local window (`QuickOpen::offer_ask`, set as quick
  open shows).
- Enter opens at the chunk's first row (the jump back returns from), then,
  once the file is in, puts the caret on the name: the first row of the
  chunk that isn't a comment and has the name as a word (`name_offset`).
  A section's heading row isn't skipped as a `#` comment.
- Follow-up: the one-query-at-a-time pattern (pending query, running task,
  stale answer dropped) now has three copies, for a shared helper in
  `kiln/crates/kiln-shell/src/picker.rs`:
  `crates/fe-workbench/src/nav_picker.rs:238` (`SymbolsPicker::run_query`,
  `update_matches` at `:295`), `crates/fe-workbench/src/quick_open.rs:320`
  (`QuickOpen::run_query`, `update_matches` at `:393`) and
  `crates/fe-workbench/src/ask_picker.rs:183` (`AskPicker::run_query`,
  `update_matches` at `:335`).
- A root change while the picker shows drops answers (the search is
  skipped once the workbench's root isn't the one it opened with); the
  picker itself isn't dismissed, since `workbench_root.rs` is outside this
  card.
