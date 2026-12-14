---
task_uid: "01m9eq2egcdqdmvfpwh2adjbzv"
task: "T892"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-structural test wrapped_block_pairs_its_reindented_rows passes: a 5-row block wrapped in if ok { } pairs each original row with its re-indented copy, the if and } rows against fillers, and novel_rows[1] is exactly those two rows"
    required: true
    manual: false
  - id: "C2"
    text: "fe-structural test split_arguments_are_layout_only passes: a call split one argument per row is one layout_only hunk with no novel rows"
    required: true
    manual: false
  - id: "C3"
    text: "fe-structural tests added_row_in_modified_hunk_sits_where_it_belongs and rows_cover_the_hunk_exactly_once pass"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-structural passes"
    required: true
    manual: false
---

# Syntax diff model III: rows inside each line hunk paired by the tokens they share, rows with novel tokens marked, layout-only hunks found (Mac T2425)

# fe-structural diff III: rows aligned by matched tokens inside line hunks

Part 3 of the syntax-aware diff (design-structural-diff.md). A `SyntaxDiff` is in
bytes; a diff view is in rows. This card turns it into what the view draws,
without changing which rows are hunks: the caller passes the **line** hunks
(`TextDiff`'s), and for each hunk `align` says which left row sits across from
which right row (by the tokens they share), which rows hold a novel token, and
whether the hunk is only layout. Rows outside hunks are byte-identical, so every
staging and apply path stays as it is.

## What to build

`crates/fe-structural/src/diff/align.rs` (new), exported from `diff`:

```rust
pub struct HunkRows {
    /// Row pairs in order, top to bottom: (Some(l), Some(r)) across from each
    /// other, (Some(l), None) a left row with a filler across, (None, Some(r)).
    /// Covers every row of the hunk on both sides exactly once.
    pub rows: Vec<(Option<u32>, Option<u32>)>,
    /// Each side's rows in the hunk that hold a novel token, sorted.
    pub novel_rows: [Vec<u32>; 2],
    /// No novel token on either side: only indentation, line breaks or
    /// layout changed.
    pub layout_only: bool,
}
pub fn align(left: &str, right: &str,
             line_hunks: &[(Range<u32>, Range<u32>)], diff: &SyntaxDiff) -> Vec<HunkRows>;
```

- Rows split as `fe_text::Text` splits them (`\r\n`, `\r`, `\n`), so row numbers
  agree with `TextDiff`'s (`crates/fe-editor/src/text_diff.rs` module docs).
- For each hunk: every matched atom pair with both ends inside the hunk votes for
  (left row, right row). Take the longest chain of votes increasing on both sides,
  weighted by vote count (a patience/LIS pass over the sorted pairs), one right row
  per left row. Rows between chain links are emitted in order, the left ones
  before the right ones (each against a filler) unless equal counts remain, when
  they pair in order.
- `novel_rows` from `diff.novel` by binary search on row starts.
- An empty `SyntaxDiff` region (both sides identical bytes) never occurs inside a
  line hunk; a hunk with no matched votes pairs as `TextDiff::fillers` does today
  (first with first, the shorter side padded at the end).

## Files

- `crates/fe-structural/src/diff/mod.rs`, `crates/fe-structural/src/diff/align.rs` (new)
- `crates/fe-structural/tests/diff_align.rs` (new)

## Precedent

sd-01 and sd-02 (this module). Row splitting as `crates/fe-editor/src/text_diff.rs`
does (T533).

## Reuse

`fe_text::Text` for row starts (already a dependency); don't write another row
splitter. The line hunks come from the caller (`TextDiff::hunks()`), so
fe-structural doesn't depend on fe-editor.

## Tests (`crates/fe-structural/tests/diff_align.rs`)

- `wrapped_block_pairs_its_reindented_rows`: a 5-row block wrapped in
  `if ok { }`: one line hunk of 5 left rows vs 7 right; `rows` pairs each original
  row with its re-indented copy, the `if` row and `}` row against fillers;
  `novel_rows[1]` is exactly those two rows; `layout_only` false.
- `split_arguments_are_layout_only`: `f(a, b, c)` vs one argument per row: one
  hunk, `layout_only` true, `novel_rows` empty on both sides.
- `added_row_in_modified_hunk_sits_where_it_belongs`: a struct literal with a
  field added in the middle and another field's value changed: the added field's
  row is against a filler at its place, not at the hunk's end.
- `rows_cover_the_hunk_exactly_once`: for every hunk in the tests above, the left
  rows in `rows` are the hunk's left range in order, the right likewise.

`cargo nextest run -p fe-structural` passes.

## Implementation notes

- Reused `fe_text::Text` for row splitting (`from_file_contents`). Offsets in a
  `SyntaxDiff` are into the text as given, so `align` subtracts the `\r`s of
  earlier `\r\n`s before asking `Text` for a row.
- `layout_only` is stricter than "no novel token": a token of the hunk matched
  with one outside it also makes it false. The line diff and the syntax diff can
  take different copies of a repeated row, which would otherwise show a removed
  statement as layout only.
- A matched atom over several rows (a block comment) votes once per row.
- Exported as `fe_structural::diff::{HunkRows, align}`; `lib.rs` is outside the
  scope, so they aren't re-exported at the crate root.
