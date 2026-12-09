---
task_uid: "01m9ce4bphwxdbgk67gyrypszz"
task: "T884"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-editor test aligned_filler_sits_at_the_added_row passes: a hunk whose right side adds a first and last row around 5 rows, aligned, gives fillers(Left) [(0,1),(5,1)] and screen_row(Left, 0) 1"
    required: true
    manual: false
  - id: "C2"
    text: "fe-editor tests row_at_screen_round_trips and bad_pairing_is_refused pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-editor test apply_ignores_alignment passes: apply and apply_rows give the same text with and without an alignment"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-editor passes with tests/text_diff.rs and tests/row_diff_cost.rs unchanged"
    required: true
    manual: false
---

# TextDiff rows can be aligned inside a hunk: fillers sit where the alignment puts them, screen rows follow, staging unchanged (Mac T2427)

# TextDiff: rows aligned inside a hunk, fillers where the alignment puts them

Part 5 of the syntax-aware diff (design-structural-diff.md), the first rendering
piece. Side by side, `TextDiff::fillers` pads the shorter side of each hunk at
the hunk's end, so a hunk that adds an `if` row above five re-indented rows
shows the five rows one row off from their originals. This card lets a caller
give a hunk its own row pairing, and makes fillers, screen rows and rows-at-screen
follow it. Without an alignment nothing changes. Independent of the fe-structural
cards: it takes plain row pairs.

## What to build

In `crates/fe-editor/src/text_diff.rs`:

```rust
/// One hunk's rows top to bottom: (Some(l), Some(r)) across from each other,
/// (Some(l), None) or (None, Some(r)) against a filler. Covers each of the
/// hunk's rows on both sides exactly once, in order.
pub type RowPairs = Vec<(Option<u32>, Option<u32>)>;

impl TextDiff {
    /// Sets hunk `ix`'s row pairing; `None` goes back to the default (the
    /// shorter side padded at the end). A pairing that doesn't cover the hunk's
    /// rows exactly once, in order, is refused (returns false, nothing set).
    pub fn set_alignment(&mut self, ix: usize, rows: Option<RowPairs>) -> bool;
    pub fn alignment(&self, ix: usize) -> Option<&RowPairs>;
}
```

- `fillers_iter(side)`: for an aligned hunk, each run of `None` on `side` becomes
  one `(row it sits above, count)`, the row being the next own row in the pairing
  or the hunk's own end; sorted overall as today. `screen_row` and
  `row_at_screen` already go through `fillers_iter`, so they follow.
- Unchanged: `hunks()`, `apply`, `apply_rows`, `removed_above`, `next_hunk`,
  `prev_hunk`, `hunk_at` (staging and navigation are by hunk, not by pairing).
- `Clone`/`PartialEq` cover the alignment.

## Files

- `crates/fe-editor/src/text_diff.rs`
- `crates/fe-editor/tests/text_diff_alignment.rs` (new)

## Precedent

T533 (`TextDiff`, fillers and screen rows; `crates/fe-editor/tests/text_diff.rs`).

## Reuse

`fillers_iter` stays the one source of fillers; `screen_row`/`row_at_screen` are
not rewritten.

## Tests (`crates/fe-editor/tests/text_diff_alignment.rs`)

- `aligned_filler_sits_at_the_added_row`: left 5 rows, right the same 5 wrapped
  by an added first and last row (left rows `l`, right rows `r`); pairing
  `[(None, r0), (l0, r1), …, (l4, r5), (None, r6)]`:
  `fillers(Left)` is `[(0,1),(5,1)]` (above the hunk's first left row and at its
  end), `fillers(Right)` empty; `screen_row(Left, 0)` is 1.
- `row_at_screen_round_trips`: for every screen row of that diff, on both sides,
  `row_at_screen` then `screen_row` gives the screen row back (fillers to the row
  below).
- `bad_pairing_is_refused`: a pairing missing a row, repeating one, or out of
  order returns false and `fillers` stay the default.
- `apply_ignores_alignment`: `apply` and `apply_rows` give the same text with and
  without an alignment set.

`cargo nextest run -p fe-editor` passes with `tests/text_diff.rs` and
`tests/row_diff_cost.rs` unchanged.

## Implementation notes

- Reused `fillers_iter` as the one source of fillers; `screen_row` and
  `row_at_screen` are unchanged.
- Each side's fillers for an aligned hunk are worked out in `set_alignment`, so
  the per-frame calls don't walk the pairs.
- `RowPairs` is at `fe_editor::text_diff::RowPairs` (lib.rs is outside scope, so
  it isn't re-exported at the root).
- A `(None, None)` pair, or an `ix` with no hunk, is refused too.
