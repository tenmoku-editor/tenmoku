---
task_uid: "01m96fwhn0gm0gf2fnxrqr7y0t"
task: "T523"
rev: 3
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui `tests::list_vim_keys` passes: `j_and_k_move_the_selection_when_vim_keys_are_on`, `gg_and_G_go_to_the_ends`, `vim_keys_are_ignored_when_off`"
    required: true
    manual: false
  - id: "C2"
    text: "references_panel.rs, quickfix_panel.rs, ai_changes_panel.rs and git_history.rs hold a kiln_ui::List and no selected + move_selection pair of their own; their existing tests (including list_vim_keys_tests.rs) pass, changed only to call the List-backed replacement (a renamed method, or reading the selection through the panel's list). hierarchy_panel.rs is not part of this card."
    required: true
    manual: false
  - id: "C3"
    text: "No other copy remains in these four: rg -n 'fn move_selection|ScrollStrategy::Nearest' crates/fe-workbench/src/references_panel.rs crates/fe-workbench/src/quickfix_panel.rs crates/fe-workbench/src/ai_changes_panel.rs crates/fe-workbench/src/git_history.rs finds nothing"
    required: true
    manual: false
---

# Single-select panels onto kiln-ui List: references, quickfix, hierarchy, AI changes and git history lose their own selection and key code (reuse audit 4c)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 4c; the user approved acting on it. Every file:line below was re-checked on `main`.

# Single-select panels onto kiln-ui List

`kiln-ui::List` (`kiln/crates/kiln-ui/src/list.rs`: selection, `set_selected`/`keep_selected`, scroll into view, up/down/home/end/page/enter via `nav_key`) is used by one view (`build_timeline_view.rs:490`). About 20 fe-workbench panels write their own `uniform_list` + `selected` + `move_selection` + `scroll.scroll_to_item(ix, ScrollStrategy::Nearest)` + `on_key_down` switch. This card moves the single-select ones first: `references_panel.rs:388`, `quickfix_panel.rs:176`, `hierarchy_panel.rs:623`, `ai_changes_panel.rs:246`, `git_history.rs:610`.
They diverged because `List` lacks vim keys (`crates/fe-workbench/src/list_vim_keys_tests.rs` shows vim navigation bolted on per panel). If `List` needs an opt-in for the vim keys those tests pin, add it to `List` once here, not per panel.
Not in this card: panels that need tree rows or multi-select (`problems_panel.rs`, `search_panel.rs`, `outline_panel.rs`, `git_panel.rs`, `plugin_panel.rs`, `commit_diff_view.rs`, `tab_switcher.rs`, `git_log.rs`) and `agents_panel.rs`, `debug_panel.rs`, `notification_inbox_view.rs` (each has its own `move_selection`); a later card per group once this one shows the shape. T1794 and T2116 touch these files on the Mac; they are not on argon, so rebase carefully if they land first.

## Files
- `kiln/crates/kiln-ui/src/list.rs`: the vim-keys opt-in, only if the panels need it.
- The five panels above: a `ListDelegate` for their rows, selection and keys from `List`; their row elements, selectors and commands unchanged.
- Tests: `kiln/crates/kiln-ui/src/tests/list_vim_keys.rs`.

## Reuse
Extends `List` and `nav_key` (made public by the stepper card) instead of a sixth `move_selection`.
This card is a draft for later: re-read the five panels before readying it; if one resists, drop it from the scope and say why.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes

- **Reused and extended:** kiln-ui `List` (`kiln/crates/kiln-ui/src/list.rs`) and its `nav_key` path.
  - `ListDelegate` gains these methods: `vim_keys` (`j`, `k`, `gg`, `G` and `o` are mapped onto the arrow, Home/End and Enter keys `nav_key` already handles), `selectable` (keys settle on the nearest row that can be selected, and a click on a row that can't does nothing), `row_id`, `click_confirms`, and `confirmed` (synchronous, before `ListEvent::Confirmed`). All have defaults, so `build_timeline_view.rs` is unchanged.
  - `List` gains `select_by(by, wrap)`, `select_end(last)`, `selection()` (an `App`-free reader) and `scroll_handle()`.
  - The pending-`g` handling follows quickfix's old `pending_g`/`focus_out`.
- **New:** `OwnedRows<O>` + `RowsOwner` in list.rs, re-exported from lib.rs. This is a delegate whose rows the owning panel holds and draws. The list keeps the selection, keys and scrolling. A confirmed row is handed back as it's confirmed, synchronously like the old row click handlers, with the rows' stamp (generation or revision). The owner checks the stamp against its current list, so a row of a replaced list opens nothing. The owner mustn't update the list inside that call; it reads the selection through `List::selection`.
- **Migrated:** `references_panel.rs`, `quickfix_panel.rs`, `ai_changes_panel.rs` and `git_history.rs`. Each now holds a `List<OwnedRows<Self>>` and has no `selected`, `move_selection` or `scroll_to_item(.., Nearest)` of its own.
  - References: its commands now call `select_by` and `select_end`. Their keymap bindings are unchanged and still take up, down, Enter and the vim keys first.
  - AI Changes: next and previous file use `select_by(±1, wrap)`. Like References, it subscribes to `ListEvent::Selected` to redraw itself, because T1794's Request changes box shows the selected file's hunks. With focus in that box, Enter reaches the box and not the list, because the list is its sibling (the check T1794 added to the panel's Enter handler is no longer needed).
  - History: keeps `q` (vim) in its own key handler.
- **Test call sites changed:** `quickfix_panel_tests.rs` now reads the selection and scroll handle through `panel.list`. `ai_changes_panel_tests.rs` calls `select_file` instead of `move_selection`, and `lsp_lens_references_tests.rs` calls `select_by`.
- **What the List adds to the migrated panels:**
  - Home, End, PageUp and PageDown keys in all four.
  - Up, Down and the vim keys in AI Changes, which had only Enter.
  - A scrollbar and `ListBox`/`ListBoxOption` accessibility.
  - In AI Changes, while "No pending changes" hides the rows, the list has no rows. The old panel kept its selection, and Enter could open that hidden row. Now the selection is dropped while the message shows.
- **Not migrated:** `hierarchy_panel.rs:623` (`move_selection`; tree rows with node-path selection and left/right) stays for the tree-rows card on kiln-ui `Tree`.
- **Fixture:** the test fixture in `tests/list_vim_keys.rs` is a small delegate of its own. `tests/list.rs`'s `Numbers`/`Host` are private to that file, which is outside the scope.
