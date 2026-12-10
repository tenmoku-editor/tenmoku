# T523: single-select panels onto kiln-ui List — where the card's criteria conflict

## Done so far

`kiln-ui::List` has a vim-keys opt-in: `ListDelegate::vim_keys(&self, cx) -> bool`
(off by default). With it on, `j`/`k` move as `down`/`up`, `gg`/`G` as `home`/`end`, and
`o` confirms as `enter`. They go through the same `nav_key` as the arrows. A `g` waits for a
second one, and any other key, a selection change or focus leaving the list drops it. This is
how `quickfix_panel.rs` already behaves (`pending_g`, `focus_out`). Tests:
`kiln/crates/kiln-ui/src/tests/list_vim_keys.rs` (C1).

## Why the panels can't move within the card's scope

C2 says the panels' existing tests must pass unchanged, and C3 says no `fn move_selection`
may remain. Several tests and one non-test caller outside the scope depend on exactly the
state and methods the card removes:

1. `crates/fe-workbench/src/quickfix_panel_tests.rs:511` reads `panel.selected` as a
   `usize` **field**. A panel without a `selected` of its own (C2) doesn't compile against it.
2. `crates/fe-workbench/src/workbench_commands.rs:994-1026` (not a test) calls
   `ReferencesPanel::move_selection`, `select_end` and `open_selected` for the
   `references_panel.*` commands. C3 bans `fn move_selection` in references_panel.rs.
3. `crates/fe-workbench/src/lsp_lens_references_tests.rs:351` calls
   `ReferencesPanel::move_selection`.
4. `crates/fe-workbench/src/ai_changes_panel_tests.rs:910` calls
   `AiChangesPanel::move_selection(true, cx)`.
5. `hierarchy_panel.rs` resists. It is a tree: the selection is a node path, its rows are
   rebuilt from the tree, `left`/`right` collapse, expand, and go to the parent or first
   child, and message rows are not selectable. Its tests also read `selected_path() -> &[usize]`
   with no `App`. It belongs with the tree-rows group, on kiln-ui `Tree`, not `List`.

Some other things the migration needs from `List` can be added inside the scope (list.rs),
and none of them change the decision:

- rows that can't be selected: References' file headers, and History's "limit" row
- a row id from the delegate, so a press on one result set's row followed by a release on the
  next set's isn't a click (quickfix, references and history put the list's generation or
  revision in the id, and tests pin it)
- a single click confirms (References outside a peek, Quickfix, History, AI Changes)
- the generation or revision captured when Enter is pressed (Quickfix's
  `a_row_opened_then_replaced_before_it_runs_opens_nothing`)
- public step, wrap and end selection methods (AI Changes' next/previous file wraps;
  References' commands)
- an owner-drawn delegate, so the panels keep their row code and test hooks
- a read handle on the selection, for test accessors that have no `App`
  (`selected(&self)` in references, history and AI changes)

## Proposal

- Drop `hierarchy_panel.rs` to the tree-rows card.
- Add to the scope `crates/fe-workbench/src/workbench_commands.rs`,
  `quickfix_panel_tests.rs`, `lsp_lens_references_tests.rs` and `ai_changes_panel_tests.rs`.
  Narrow C2 to: those tests change only by calling the List-backed replacement (a renamed
  method, or reading the selection through the panel's list).
- Alternatively, split the card. History (no conflicts) goes first in this card, and the
  other three go to a follow-up with the scope above.

## Rev 2 (scope widened to the callers and tests)

Added to `List` in list.rs, all defaulted so `build_timeline_view.rs` is unchanged:
- `ListDelegate::selectable`: keys settle on the nearest row that can be selected, and a
  click on a row that can't does nothing.
- `ListDelegate::row_id`: each row's id carries its result set's generation or revision.
- `ListDelegate::click_confirms`: one click confirms the row.
- `ListDelegate::confirmed`: called synchronously as a row is confirmed, before
  `ListEvent::Confirmed` goes out.
- `List::select_by(by, wrap)` and `List::select_end(last)`.
- `List::selection()`: an `App`-free reader, for `selected(&self)` accessors that tests outside
  the scope call (`list_vim_keys_tests.rs`, `git_history_tests.rs`, `typed_command_ids_tests.rs`).
- `List::scroll_handle()`.

Still needed: one owner-drawn delegate shared by the four panels. The panels keep their rows'
data and row elements, which their test hooks (`shown_rows`, `built`, `drawn`, `test.rows`)
read without `App`. The list asks the owner for each row and hands it a confirmed row, deferred,
with the generation or revision as it was at the key press. This shared delegate and its owner
trait are new public kiln-ui types. `list` is a private module, so they need a re-export in
`kiln/crates/kiln-ui/src/lib.rs:78`, which is outside the scope. Without it, each panel needs
its own copy of the same forwarding delegate. I tried a worker respec to add lib.rs, but the
session's permissions refused it, so the lead has to add it.

## Rev 3 (lib.rs in scope)

`OwnedRows<O>` and `RowsOwner` are in list.rs and re-exported from lib.rs. A confirmed row is
handed to the owner synchronously, as the old row click handlers ran: References tests check
that a click starts the open within the click's update. A deferred call failed those tests.
References subscribes to `ListEvent::Selected` to notify itself, because the peek's excerpt
observes the panel and the selection moving now happens on the list.
