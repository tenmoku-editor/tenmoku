---
task_uid: "01ma5kx6c42wj26dzjn2bbvt4q"
task: "T2587"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::lsp_nav::goto_definition_to_an_offscreen_target_lands_near_the_top, an_outline_click_lands_near_the_top and a_references_jump_lands_near_the_top pass: the target row ends scroll_off rows from the top"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::lsp_nav::find_next_still_scrolls_the_minimum passes, and the existing reveal_tests and primary_reveal_tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui near_top_reveal tests pass: an offscreen target lands scroll_off rows from the top, a visible target doesn't scroll, a target near the end of the file clamps, and with sticky scroll on the target isn't under the band"
    required: true
    manual: false
  - id: "C4"
    text: "T74's spec Decided line says navigation jumps land near the top and other reveals scroll the minimum"
    required: true
    manual: false
---

# Navigation jumps (go to definition and friends, references, Outline clicks, call hierarchy) put the target near the top, scroll_off rows below the sticky band, instead of scrolling the minimum

## Problem

USER-reported 12-18. vim `gd` on an `edit` call jumped to `pub fn edit` (fe-buffer/src/buffer.rs:2357)
but left it 3 rows from the window's bottom, at the scrolloff margin, with the body out of view.
A navigation jump should put its target near the top.

Cause: `nav.rs` `target_of` (~521) -> `Reveal::bytes` -> `Pane::open_at` -> `Reveal::select`
(pane.rs ~2935) -> `EditorView::select_and_reveal` (view.rs ~1181) sets autoscroll, and fe-display
`layout.rs` (~1352) scrolls the minimum. T74's spec (docs/specs/9b1bk2bnmh-let-a-host-select-a-range-in-an.md,
"## Decided") chose that: "Centring can be a flag later if jumps feel disorienting." That time is now.

## Fix

- Add a near-top placement: an `EditorView` method (or a placement argument) that sets a view flag,
  and a `Reveal` field that `Reveal::select` passes on. `select_and_reveal` stays minimal for every
  other caller.
- On the next frame, in element.rs beside `sticky_reveal` (~2272):
  - If the target row is already fully visible (below the sticky band, above the bottom margin),
    leave the scroll alone.
  - Else put the row `scroll_off` rows below the band its scopes form. Reuse
    `sticky_scroll::reveal_top` and `scroll_margin`, as zt does; don't write a second copy.
  - Clamp at the end of the file, and keep the smooth-scroll glide.
- Near-top for:
  - go to definition, declaration, type definition and implementation (`target_of`, so the
    definitions picker and workspace symbols too);
  - references jumps (`list_jump` in nav.rs ~474: references_panel, peek_references);
  - Outline panel clicks (outline_panel.rs ~349, which calls `select_and_reveal` directly);
  - call hierarchy jumps (hierarchy_panel.rs ~950).
- Leave minimal: back/forward, the find bar, project search, next/prev diagnostic and the Problems
  panel, TODO, conflicts, hunks, quick open file:line, bookmarks, breakpoints and debugger frames.
  Go to Symbol in File already previews a third of the way down; leave it.
- Update T74's spec "## Decided" line: navigation jumps land near the top, and other reveals still
  scroll the minimum.

## Tests

Regression tests, in `crates/fe-workbench/src/tests/lsp_nav.rs` (an existing file the regression
stage carries to base, so base APIs only: the scroll is readable through `EditorView::scroll_position`).
Each must fail at base:
- `goto_definition_to_an_offscreen_target_lands_near_the_top`: gd to a definition well below the
  window puts its row `scroll_off` rows from the top.
- `an_outline_click_lands_near_the_top`
- `a_references_jump_lands_near_the_top`

Also in lsp_nav.rs, not a regression test (it passes at base):
`find_next_still_scrolls_the_minimum`.

Unit tests for the placement go in a NEW file `crates/fe-gpui/src/view/near_top_reveal.rs`, declared
from view.rs under `#[cfg(test)]`. Don't add them to `reveal_tests.rs`: the regression stage carries
`*_tests.rs` files to base, where the new API doesn't exist, and the finish stops at infra. Cases:
- an offscreen target lands `scroll_off` rows from the top;
- an already-visible target doesn't scroll;
- a target near the end of the file clamps;
- with sticky scroll on, the target isn't hidden under the band.

## Implementation notes

- `EditorView::select_and_reveal_near_top` (view.rs) is `select_and_reveal` plus a `reveal_near_top`
  flag; `changed()`, a vim scroll, the wheel and the host placing the view clear it. The frame
  (element.rs) handles it beside `sticky_reveal`, through the same `revealed` path, so the across
  scroll, the glide and the wait for a parse while the band's scopes aren't known are shared.
- `sticky_scroll::near_top` reuses `reveal_top`: its loop is now `top_under_band`, with a gap
  (0 for a header click, `fe_display::scroll_margin` for a jump). A target already whole below
  the band and above the bottom margin leaves the scroll alone; one near the end clamps where
  autoscroll shows the last row (G's place), and never past the bottom margin.
- Deviation: no `Reveal` field. `Reveal` is built by struct literal in ~15 files outside this
  card's scope (lsp_links, chat_panel, search_panel, problems_panel, quick_open…), which a new
  field would break. Instead pane.rs carries a `Placement` (Minimal / NearTop) beside the reveal
  through its open path (`Placed`), `Reveal::select` takes it, and `Pane::open_at_near_top` and
  `open_at_keeping_focus_while`'s new argument set it. `nav.rs` `open_location` (go to definition
  and kin, definitions picker, workspace symbols, `list_jump` for references and peek
  references) and the call hierarchy use NearTop; back/forward (`open_range`) and every other
  `open_at` caller stay minimal.
- The near_top_reveal.rs tests copy the Rust source of sticky_scroll_click_tests.rs
  (`source()` there, ~line 39) and a small editor fixture; that file is outside scope, so the
  shared fixture could move into a view test-support module in a follow-up.
