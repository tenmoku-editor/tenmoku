---
task_uid: "01m8hjaqvfzsvcmskzv1cst0f5"
task: "T769"
rev: 2
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "`cargo nextest run -p kiln-shell filtered_rows::` passes: `refilter_keeps_matching_rows_in_row_order_with_char_indices`, `an_empty_query_matches_every_row`, `case_is_ignored_including_multi_char_lowercase`, `subsequence_matches_what_the_toolbar_picker_matched`, `matches_updated_is_deferred_out_of_the_update` (kiln/crates/kiln-shell/tests/filtered_rows.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "The eleven delegates use `FilteredRows` and the existing picker tests in fe-workbench pass with their assertions unchanged (symbol_picker_tests.rs reads the delegate's `items` and `matches` fields, which change type: only those two reads change)"
    required: true
    manual: false
  - id: "C3"
    text: "No other copy remains: `rg -n 'fn subsequence\\(' crates kiln/crates` finds only `kiln/crates/kiln-shell/src/fuzzy.rs` and the deliberate fork in `kiln/crates/kiln-shell/src/command_palette.rs`, and `rg -n '\\.matches_updated\\('` over the eleven delegate files finds nothing (each defers through `Picker::defer_matches_updated`)"
    required: true
    manual: false
---

# kiln-shell FilteredRows and one subsequence: the picker delegates' verbatim refilter moves into the framework (reuse audit 8) (Mac T2166)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 8; the user approved acting on it. Every file:line below was re-checked on `main`.

# kiln-shell FilteredRows and one subsequence

kiln-shell has the framework (`PickerDelegate`, `Picker`, `kiln/crates/kiln-shell/src/picker.rs`) and fe-workbench has 38 delegates; the duplication is inside the delegates. Eleven of them carry the same `refilter`: lowercase the query to `Vec<char>`, `rows.iter().enumerate().filter_map(|(ix, row)| Some((ix, subsequence(&query, &row.label)?)))`, `cx.notify()`, then `cx.defer(|..| picker.matches_updated(true, cx))` under the comment "`Picker::matches_updated` borrows the picker, which is being updated now": `buffer_picker.rs:90`, `config_files_picker.rs:188`, `git_files_picker.rs:203`, `diagnostics_picker.rs:175`, `keymaps_picker.rs:255`, `todo_picker.rs:523`, `recent_picker.rs:311`, `symbol_picker.rs:182`, `buffer_lines_picker.rs:275`, `spell_commands.rs:138`, `toolbar_picker.rs:322`. `subsequence` itself lives in `toolbar_picker.rs:460` and 18 files import it from there.
(`harpoon.rs:666`, `workbench_commands.rs:2538`, `vim_pick.rs:68`, `lsp_code_actions.rs:479`, `snippet_picker.rs:141`, `debug_session/picker.rs`, `task_commands.rs` use `subsequence` with their own shape; they keep working through the re-export below and are a follow-up. `kiln-shell/src/command_palette.rs:195` has a deliberately different `subsequence` (strips whitespace, first match only): leave it. The frizbee index adapters in `fe-project/finder.rs` and `fe-nav/index.rs` are out of scope.)

## Files
- `kiln/crates/kiln-shell/src/fuzzy.rs` (new): `subsequence(query: &[char], text: &str) -> Option<Vec<usize>>`, moved verbatim from `toolbar_picker.rs` (the multi-char-lowercase handling stays), exported from `lib.rs`.
- `kiln/crates/kiln-shell/src/picker.rs`: `FilteredRows<R>` (rows + `matches: Vec<(usize, Vec<usize>)>`; `refilter(&mut self, query: &str, key: impl Fn(&R) -> &str)`, `rows()`, `matches()`, `row(ix)`), and a helper that does the `cx.notify()` + deferred `matches_updated` once. The delegates keep their own post-steps (buffer_picker selects the previous buffer after the update).
- The eleven delegates above hold or use `FilteredRows`. `toolbar_picker.rs` re-exports `kiln_shell::fuzzy::subsequence` as `pub(crate) use` so the other importers compile unchanged.
- Tests: `kiln/crates/kiln-shell/tests/filtered_rows.rs`.

## Reuse
Extends the picker framework with what every delegate re-wrote. T2116 holds `diagnostics_picker.rs`; this card waits for it.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

Reused and extended: kiln-shell's `Picker`/`PickerDelegate` (`kiln/crates/kiln-shell/src/picker.rs`) and `Picker::matches_updated`; the toolbar picker's `subsequence`, moved verbatim into `kiln/crates/kiln-shell/src/fuzzy.rs`; fe-ui's `char_ranges` for the byte-range highlights.

- `fuzzy::matching(query, (row, label)s)` is the one copy of the refilter loop (lowercase the query, `subsequence` each label). `FilteredRows<R, S = Vec<R>>` holds rows in any `S: AsRef<[R]>` and its matches: `new`/`set_rows` (nothing matched until refiltered, as each delegate had it), `all` (every row matched, the empty query's answer, for the delegates that opened with all rows matched), `refilter`, `refilter_where` (todo_picker's leading-keyword kind filter), `rows`, `matches`, `row(ix)` and `get(ix)` (a match's row). git_files_picker keeps the shared kept list it hands between openings without copying: its rows went from `Arc<Vec<Row>>` to `Arc<[Row]>`.
- `Picker::defer_matches_updated(cx, new_query)` and `defer_matches_updated_then(cx, new_query, then)` defer `matches_updated` out of the update, then the delegate's own step (buffer_picker's previous buffer, toolbar_picker's row to select, git_files_picker's kept selection). They do not `cx.notify()` first, unlike the spec's sketch: diagnostics, keymaps, todo, symbol and buffer_lines never did, because diagnostics, todo, symbol and buffer_lines preview the selection from an `observe_self`, and a notify before the deferred select would preview the old selection's row of the new matches (symbol_picker's doc says so). The deferred `select` notifies, in the same effect flush, so dropping the earlier notify from the other six changes nothing drawn.
- git_files_picker's kept selection now runs `matches_updated(false)` before its `select(ix)`; both only set the selection and scroll target, the second winning, as before.
- Highlights are stored as char indices and turned into byte ranges as a row draws (recent, symbol, buffer_lines, spell, toolbar), where those five stored ranges before.
- toolbar_picker's rows are three kinds in one `List`; it holds a `FilteredRows<SharedString>` of the list's labels, row for row, set whenever the list is (`set_list` and the directory read landing).
- Respec: symbol_picker_tests.rs read `delegate.items[0]` and `delegate.matches[0].1` (byte ranges); those two reads now go through `items.rows()` and `highlights(0)`, assertions unchanged. C3's greps were narrowed: `fn subsequence` also matched test fns (C1's own `subsequence_matches_what_the_toolbar_picker_matched`, `buffer_lines_picker_tests.rs:115`), and the comment grep matched `run_widget_debug.rs:475`, a different deferral (see below).

Copies found but not migrated (out of scope, follow-ups):
- `crates/fe-workbench/src/harpoon.rs:663` (`rematch`): the same refilter, rows + `matches`, a `FilteredRows` fit.
- `crates/fe-workbench/src/run_widget_debug.rs:470`: refilter then a deferred `select(first_pick)` under the same comment; `defer_matches_updated_then` would fit once its first pick is expressed as a `then`.
- The other `subsequence` users the spec lists (`workbench_commands.rs:2538`, `vim_pick.rs:68`, `lsp_code_actions.rs:479`, `snippet_picker.rs:141`, `debug_session/picker.rs:46`, `task_commands.rs:231`) still import it through toolbar_picker's `pub(crate) use kiln_shell::fuzzy::subsequence`.
