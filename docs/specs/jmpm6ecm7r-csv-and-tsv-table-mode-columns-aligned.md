---
task_uid: "01m8tea8ht4m5mt2jmpm6ecm7r"
task: "T2319"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::csv_table passes: a.csv id,name rows pad so every second field starts at the same x; typing in a field re-aligns after the delay and saving writes exactly the typed bytes (read back); the header pins after scrolling; csv.toggle_table_mode removes and restores the padding; a .tsv aligns; a 60,000-record file gets no padding and one status message; a.txt gets nothing"
    required: true
    manual: false
  - id: "C2"
    text: "csv.toggle_table_mode (CSV: Toggle Table Mode) is a typed command with context editor \u0026\u0026 csv, the flag set only on csv and tsv editors; command_catalog_tests pass with it listed; cargo nextest run -p fastedit --test user_docs_fresh passes"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-workbench passes"
    required: true
    manual: false
---

# CSV and TSV table mode: columns aligned with virtual padding and the header row pinned while scrolling, on by default with CSV: Toggle Table Mode, the text unchanged and editable (T2319 part 3; rainbow columns already exist, T1300)

# CSV and TSV table mode: aligned columns and a pinned header row, the text unchanged

User request (2026-12-02): "CSV/TSV table mode: aligned columns, per-column
colours (rainbow CSV), sticky header row, sort/filter view, while the file
stays plain text and editing still works." This card does the editor part:
aligned columns and the sticky header. It is part 3 of 3 (T2319 was split at
size l): it uses `EditorView::set_virtual_padding` and
`EditorView::set_sticky_header` from the fe-gpui card and `csv_records` from
the records card, both dependencies. The sort and filter grid is T2320, which
depends on this card (it reuses this card's `csv.ftl` and the `csv` key
context flag).

## What's there

- Per-column colours are done (T1300): `crates/fe-grammar-csv`,
  `crates/fe-syntax/queries/csv.scm`. `x.csv` is csv; `x.tsv` and `x.tab` are
  tsv. Nothing changes there.
- A workbench feature that follows every open editor, re-found after edits
  rest on a background thread: `crates/fe-workbench/src/reassigned_underline.rs`
  (`init` from `lib.rs`, `observe_new` on the Workbench, `open_editors`,
  per-editor `follow`). Build table mode the same way; don't copy its slot
  bookkeeping if it can be shared (record what in Implementation notes).
- A language-gated command context: `notebook.rs` sets
  `editor.set_key_context_flag(FLAG, true, cx)` and its commands use
  `context = "editor && notebook"`.

## Change

New module `crates/fe-workbench/src/csv_table.rs`, `init` from `src/lib.rs`:

- For an editor whose language is csv or tsv, table mode is on by default
  and the editor gets the `csv` key context flag. Records come from
  `csv_records::records`. Each column's width is the widest field's display
  width, capped at 40. Each field narrower than its column gets virtual
  padding after it, before its separator, so separators line up. A field
  over the cap isn't padded, and that row's later columns shift (Rainbow
  CSV's limit). For tsv, padding before each tab gives every row the same
  tab stops. A record spanning several rows: only its first row is aligned
  (known limit).
- The header is the first record's rows (`set_sticky_header`).
- Worked out on the background executor from a text snapshot when edits have
  been quiet for 100 ms. A newer version drops an older result. Between
  results the padding follows edits as anchors do.
- Files over 50,000 records or 10 MB get no padding and no header. A status
  message says so once per editor ("Table mode is off for files this large").
- `csv.toggle_table_mode`, "CSV: Toggle Table Mode", a typed command in
  `workbench_commands.rs` with `context = "editor && csv"`, turns it off and
  on for that editor. Off, the editor is as it is today (padding and header
  cleared).
- Strings in a new `l10n/en-US/csv.ftl`, listed in `src/l10n.rs`; the title
  in `commands.ftl`.

Editing works as in any editor: typing changes the text only, and its column
re-aligns after the quiet delay. Vim motions (`w`, `e`, `f,`, `$`, `|`) move
over the text; padding isn't a column. Undo, save and the dirty state only
ever see the text.

## Tests

New file `crates/fe-workbench/src/tests/csv_table.rs`, declared in
`src/tests/mod.rs`: opening `a.csv` with `id,name\n1,Alexandra\n22,Bo\n` pads
so every second field starts at the same x. Typing in a field re-aligns after
the delay, and saving writes the bytes typed, with no padding (read the file
back). The header pins after scrolling. `csv.toggle_table_mode` removes and
restores the padding. A `.tsv` aligns its tabs. A 60,000-record file shows no
padding and one status message. `a.txt` gets nothing.

`command_catalog_tests.rs` lists the command where the palette lists editor
commands; `docs/user/src/reference/commands.md` is regenerated
(`cargo nextest run -p fastedit --test user_docs_fresh` passes).
`cargo nextest run -p fe-workbench` passes.

## Not in this card

- Sorting and filtering: T2320.
- Semicolon or pipe separated `.csv`. The csv grammar colours by commas, so
  this follows it.

## Implementation notes

Worker notes (T2319):

- **Reused.** `EditorView::set_virtual_padding` / `clear_virtual_padding` /
  `set_sticky_header` (fe-gpui, T2395), `csv_records::records` and
  `display_width`, `quickfix_commands::say` for the status message (the
  editor's vim message with vim on, a toast otherwise), the notebook's
  `set_key_context_flag` + `editor && <flag>` command pattern, and the tests
  reuse `tests::reassigned_underline`'s `workbench`, `open`, `write` and
  `settle` helpers.
- **Measuring.** Fields are measured as fe-display lays their row out
  (`csv_table.rs` `cells`): a tab, the separator in tsv or a char in a csv
  field, reaches the next tab stop counting each char as one column
  (`ExpandedRow`), and padding before it doesn't move that stop; every other
  char is as wide as its display width. Each column's span (field plus
  separator) is the widest row's, a field over the cap counted at the cap,
  and each narrower field is padded by the difference. The editor's tab size
  is part of what a table is worked out for.
- **Slot bookkeeping not shared.** `csv_table.rs` follows editors the way
  `reassigned_underline.rs` does (`init`/`adopt`/`follow`, a slot per editor
  with a rest-then-background task), but its slots hold different state (no
  decoration provider to hand out or take back from splits, no parse
  retries), so only the observe/adopt skeleton is alike: about 40 lines,
  `reassigned_underline.rs:139-216` and `csv_table.rs` `init`/`adopt`. A
  shared "follow each open editor" helper in fe-workbench would serve both;
  reassigned_underline.rs is outside this card's files. Follow-up.

Worker notes, review round 1 (T2319):

- **F1.** `follow` syncs the `csv` flag before its early returns, and when
  the editor is back where the shown table was made (a language set and
  taken off, table mode off, on and off) it drops the pending search.
  `landed` also checks the editor still wants a table of that language,
  tab size and switch. Test: `changes_undone_within_the_rest_leave_no_table`.
- **F2.** See Measuring above; unit tests for a tab inside a csv field and a
  wide char before a tsv tab.
- **F3.** The tests use the shared `tests::toasts`.
