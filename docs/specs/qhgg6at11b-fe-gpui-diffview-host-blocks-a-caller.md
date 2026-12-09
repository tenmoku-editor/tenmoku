---
task_uid: "01m9cd62z0bng7g7qhgg6at11b"
task: "T2420"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui test diff_view_side_blocks passes: a 3-row Lines block after right row 5 shows with a 3-row filler at the mapped left row and later rows stay aligned; a left block mirrors it; an anchor inside a hunk puts the filler at the hunk's end"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test diff_view_side_blocks passes: the blocks survive a re-diff after an unrelated edit and the inline toggle; a block whose row is gone is dropped"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-gpui passes with the diff view tests unchanged"
    required: true
    manual: false
---

# fe-gpui DiffView: host blocks a caller adds on one side stay beside the diff's own through re-diffs, folds and the inline toggle, with an equal filler on the other side so rows stay aligned

# fe-gpui DiffView: host blocks a caller adds on one side stay beside the diff's own, with an equal filler on the other side so the rows stay aligned

Part 6 of GitHub pull requests (phase 1); an fe-gpui primitive with no
visible change on its own. Card 08 puts review threads under lines in a
file's DiffView, but `DiffView::show_blocks` (`crates/fe-gpui/src/diff_view.rs:622`)
calls `set_blocks` on each side with the diff's own blocks (hunk headers,
fillers, inline removed rows), replacing anything else. A caller needs to add
blocks to one side that survive re-diffs, folds and the inline toggle, and
the other side needs a filler of the same height there so the two columns
stay row-aligned.

## What to build

In `crates/fe-gpui/src/diff_view.rs` (and `diff_view/inline.rs` for the
inline placement):

- `DiffView::set_side_blocks(&mut self, side: Side, blocks: Vec<HostBlock>,
  cx)` and `clear_side_blocks(side, cx)`. Blocks are any `HostBlockKind`
  (`view/host.rs:66`: `Lines`, `Reserve`, `Filler`), each anchored after a
  row of that side.
- `blocks_of(ix)` (`:632`) merges them with the diff's own: on its side the
  caller's block after its row (after a hunk header or filler already there
  at that row); on the other side a `Filler` of the same row count at the
  row the anchor maps to (`TextDiff::screen_row` / `row_at_screen`,
  `fe-editor/src/text_diff.rs:134`, `:144`); an anchor inside a hunk maps to
  the hunk's end on the other side.
- Inline mode (only the right view shows): right-side blocks as is;
  left-side blocks after the inline removed rows they follow
  (`inline::removed_blocks`).
- Kept across a re-diff (an edit to either side's model), refold and the
  inline toggle; dropped
  if the row no longer exists. A folded region hides blocks inside it.

## Precedent

Peek's Reserve block that keeps other blocks (`fe-workbench/src/peek.rs:210`
`reserve`), b34fc8692 (T1149); DiffView B3 headers and fillers
(`crates/fe-gpui/tests/diff_b3.rs`).

## Tests (new file)

`crates/fe-gpui/tests/diff_view_side_blocks.rs` (a `TestAppContext` window,
as `tests/diff_b3.rs`):

- a 3-row `Lines` block after right row 5 shows on the right and a 3-row
  filler on the left at the mapped row; rows after it stay aligned
  (`screen_row` equal on both sides);
- a left-side block mirrors that;
- an anchor inside a hunk puts the filler at the hunk's end;
- the blocks survive an unrelated edit to the right model (re-diff) and
  the inline toggle; a block whose row is gone is dropped;
- `cargo nextest run -p fe-gpui` passes with the diff view tests unchanged.

## Implementation notes

- `DiffView::set_side_blocks` / `clear_side_blocks` keep the caller's blocks in `side_blocks`; `blocks_of` appends them (and the fillers across) via `host_blocks`. "After row r" is `above: r + 1`. Mapping: `other_row` (diff_view.rs) and `inline::left_block_row`.
- Blocks past a side's row count are dropped in `land` and on set. Re-diffs otherwise keep the row numbers as given.
- Reused `HostBlock`/`HostBlockKind`, the existing `blocks_of` merge and `show_blocks`; no new widgets.
