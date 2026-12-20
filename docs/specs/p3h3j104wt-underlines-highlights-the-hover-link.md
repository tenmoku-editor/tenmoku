---
task_uid: "01ma5kg7ydxkh1zwp3h3j104wt"
task: "T2586"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui test a_parameter_hint_before_a_mutable_variable_is_not_underlined passes: a coloured underline on a mutable variable after a parameter hint starts at or after the hint pill's right edge"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test a_squiggle_after_a_parameter_hint_starts_at_its_first_character passes"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui test a_hover_link_underline_after_a_parameter_hint_starts_at_its_first_character passes, with the underline in the variable's colour, not the hint's"
    required: true
    manual: false
  - id: "C4"
    text: "the existing fe-gpui syntax_underline, hover and squiggle tests pass unchanged, and the fe-gpui screenshot example passes"
    required: true
    manual: false
---

# Underlines, highlights, the hover link underline and diagnostic squiggles start at their first character, past an inlay hint there: a parameter hint before a mutable variable isn't underlined

## Problem

USER-reported 12-18. When an inlay hint sits right before a decorated range, the underline, highlight,
hover link underline or diagnostic squiggle starts under the hint instead of under the range's first
character. Example: with rainbow variables or Yohen's `variable` underline on, a parameter hint
`offset:` before a mutable variable `at` gets underlined along with `at`.

Found on origin/main 11b9421 and checked again at 1b6c73a69:

- `crates/fe-gpui/src/element/decorations.rs`, `Decorations::layout`, in the
  `Highlight | Underline | SyntaxUnderline` arm. When the underline has its own colour (`name_color`
  is Some, as Yohen's `variable` and the rainbow names are), the single piece is pushed with
  `past_inserted = false`. So its left edge is `row.x_for_offset(start)`
  (`ExpandedRow::to_display`), the x before any hint at that column. The colour-less path from T1229
  (a548bce8) already uses `to_display_after_hints` and pushes `past_inserted = true`. Pushing that
  piece with `past_inserted = true` should fix it. The right edge is already correct.
- `crates/fe-gpui/src/element.rs` `underlines()` (the hover link underline, ~line 3784): its left edge
  comes from `x_for_offset(start)`, and its colour from `to_display(start)`, which is the hint's
  colour.
- The diagnostics squiggle layout in `element.rs` (~line 3902): its left edge comes from
  `x_for_offset(start)`.

## Fix

Start all four at their first character, past any inlay hint at that spot: the same left-edge rule as
the colour-less path, `to_display_after_hints` and past the inlay range. The hover link underline takes
its colour from the character, not the hint. Right edges and multi-row pieces don't change. Reuse the
existing `display` / past-inserted helper rather than writing a second copy; if each site needs it,
factor it into one function in decorations.rs or element.rs.

## Tests

The regression tests go in a new `crates/fe-gpui/tests/underline_past_inlay.rs`, written against base
APIs only (`EditorView::drawn_annotations()`: `inlay_hints` pills, `underlines`, `highlights`). Each
one draws a parameter hint right before a mutable variable and asserts that the piece's left edge is
at or after the hint pill's right edge.
- `a_parameter_hint_before_a_mutable_variable_is_not_underlined`: a coloured underline
  (`name_color` Some, e.g. Yohen's palette with rainbow variables on), the bug above.
- `a_squiggle_after_a_parameter_hint_starts_at_its_first_character`: a diagnostic on the variable.
- `a_hover_link_underline_after_a_parameter_hint_starts_at_its_first_character`: the hover link
  underline, which also checks its colour is the variable's, not the hint's.

The existing tests in `crates/fe-gpui/src/element/syntax_underline_tests.rs` and the hover and
squiggle tests must keep passing.

## Implementation notes

- One helper pair in `crates/fe-gpui/src/element.rs`, `start_column` (the former
  `display` closure of `decorations.rs`) and `start_x`, serves highlights,
  underlines, the hover link underline and squiggles. `start_x` leaves
  `RowLayout::x_for_offset` in place unless something is inserted before the
  character.
- The tests reuse `fe_test_support::draw` and gpui's `painted_quads` (the hover
  link underline isn't in `drawn_annotations`).
- Not changed, possible follow-up: `EditorView::drawn_color`, `drawn_font_id`
  and `drawn_strike` (test accessors in `element.rs`) still use `to_display`, so
  at a byte with a hint before it they read the hint's placeholder.
- Carried finding T2581 F2 (row-scoped decorations anchored in an unshaped
  prefix, `decorations.rs` `shown_runs`) is **not fixed, needs a follow-up**:
  it can't be done within this card's scope. `DecorationProvider::decorations`
  (`crates/fe-editor/src/decorations.rs:229`) takes only a byte range, so
  finding them means querying the whole long row, which the finding's fix rules
  out for log styling, or a row-scoped query added to that trait and its
  providers.
- Seen failing intermittently, also on the base source, both on font ids:
  `styled_spans::a_styled_row_has_one_run_per_style_change` and
  `cursive_faces::cursive_draws_italic_without_a_family`.
