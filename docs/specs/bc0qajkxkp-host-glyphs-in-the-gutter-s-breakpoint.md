---
task_uid: "01m8te9zxfsq6kj0bc0qajkxkp"
task: "T2316"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui test lane_glyphs::glyphs_draw_in_the_lane_and_follow_edits passes: Run on row 2 and Bookmark on row 4 are drawn centred in the 16 px lane (DrawnGutter reports them), a line inserted above moves them to rows 3 and 5, and every row still draws its number"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test lane_glyphs::a_click_runs_the_hosts_callback_not_a_breakpoint passes: with breakpoint handlers and on_click both set, a click on the Run glyph calls on_click(0, 2) once, on_toggle is not called and the carets don't move; a click on row 2's number still toggles a breakpoint"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui test lane_glyphs::breakpoints_draw_over_glyphs passes: a breakpoint on a glyph's row draws its dot and no glyph; without on_click a click on a Bookmark glyph toggles a breakpoint as before"
    required: true
    manual: false
  - id: "C4"
    text: "fe-gpui test lane_glyphs::glyphs_are_named_buttons passes: each glyph in view is an AccessKit node named by its label, a Button with Click when on_click is set, else a Label"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-gpui passes with breakpoint_gutter, gutter_b3 and gutter_glyph_tests unchanged, and cargo clippy -p fe-gpui --all-targets passes; no theme token is added and no screenshot golden changes"
    required: true
    manual: false
---

# Host glyphs in the gutter's breakpoint lane: EditorView::set_lane_glyphs draws a Run, Stop or Bookmark glyph per row that follows edits, calls the host on click instead of toggling a breakpoint, and is a named button for assistive technology

# Host glyphs in the gutter's breakpoint lane

User request (2026-12-02), for the HTTP client: "put the run http request
buttons in the gutter". Named bookmarks want a gutter mark too. Both cards
build on this one; it adds the fe-gpui seam only, and no host uses it yet.

## What's there (main @ 8b7bf59b5)

- The gutter's first column is a 16 px lane left of the line numbers, always
  reserved (`crate::element::GUTTER_LANE`; T1849, T1894). Only the
  debugger draws in it: `EditorView::set_breakpoints` and
  `set_breakpoint_handlers` (`crates/fe-gpui/src/view/breakpoints.rs`),
  painted by `paint_breakpoint` in `element.rs` as paths
  (`PathBuilder`), not SVGs. With handlers, a plain left click on the lane
  or the number toggles a breakpoint; a right click opens its menu; after
  a rest the row's tooltip says what's there; each row is an AccessKit
  button.
- `EditorView::set_gutter_glyph` holds one host glyph (the lightbulb) in the
  mark slot right of the numbers. It is one glyph per editor, so it can't
  carry a glyph per request or per bookmark.
- Lenses (`crates/fe-gpui/src/lens.rs`) are rows above the text, not the
  gutter.

## Change

Add `EditorView::set_lane_glyphs` in a new `crates/fe-gpui/src/view/lane_glyphs.rs`,
exported from `lib.rs`:

```rust
pub struct LaneGlyph { pub row: u32, pub kind: LaneGlyphKind, pub label: SharedString }
pub enum LaneGlyphKind { Run, Stop, Bookmark }
pub fn set_lane_glyphs(&mut self, version: Version, glyphs: Vec<LaneGlyph>,
                       on_click: Option<Rc<dyn Fn(usize, u32, &mut Window, &mut App)>>);
pub fn lane_glyphs(&self) -> Vec<LaneGlyph>; // rows as edits have moved them
```

- **Rows** are buffer rows of the text at `version`, anchored at each row's
  start with `Bias::Right` as breakpoint marks are, so they follow edits
  until the host sets them again. Two on one row show the first.
- **Drawing.** Centred in the lane (`breakpoint_slot`), sized as a
  breakpoint's dot, drawn as paths beside `paint_breakpoint`: Run a
  right-pointing filled triangle, Stop a filled square, Bookmark a ribbon
  (a rectangle with a notch cut from its foot). Use colours the editor
  palette already has (Run and Stop as the test lens's or the debugger's
  frame arrow, Bookmark the accent); add no theme token (a new token group
  breaks `crates/fe-config/tests/design_role_tokens.rs`). A breakpoint or
  a frame arrow on the same row draws instead of the glyph.
- **Pointer.** With `on_click` set, a plain left click on a row's glyph
  in the lane calls `on_click(index, row)` and nothing else: it doesn't
  toggle a breakpoint or move the carets. Without `on_click`, or on a row
  with no glyph, the lane behaves as today. A click on the number still
  toggles a breakpoint when the host gave breakpoint handlers. The pointer
  is a hand over a clickable glyph. After a rest, the tooltip is the
  glyph's `label`.
- **Assistive technology.** Each glyph in view is a node named by its
  label: a Button with `AccessibleAction::Click` calling `on_click` when
  there is one, else a Label. Follow the breakpoint layer's pattern and
  `view/lens_targets.rs` (T1964).
- **Test API.** `DrawnGutter` (`element.rs`) gains the lane glyphs the
  frame drew (row, kind, bounds), as it reports breakpoints. Add a
  doc-hidden `click_lane_glyph(row)` only if the tests can't click by
  bounds.
- Without a gutter (`EditorView::set_gutter`) nothing draws and nothing
  is clicked.

## Tests

New file `crates/fe-gpui/tests/lane_glyphs.rs`, written as
`tests/breakpoint_gutter.rs` is (drawn editor, `drawn_gutter`):

- `glyphs_draw_in_the_lane_and_follow_edits`: Run on row 2 and Bookmark
  on row 4 draw centred in the lane. A line inserted above moves them to
  3 and 5. The line numbers still draw.
- `a_click_runs_the_hosts_callback_not_a_breakpoint`: with breakpoint
  handlers and `on_click` both set, a click on the Run glyph calls
  `on_click(0, 2)` once. `on_toggle` isn't called and the carets don't
  move. A click on row 2's number toggles a breakpoint.
- `breakpoints_draw_over_glyphs`: a breakpoint on a glyph's row draws the
  dot and no glyph. Without `on_click`, a click on a Bookmark glyph
  toggles a breakpoint as before.
- `glyphs_are_named_buttons`: each glyph in view is an AccessKit node named
  by its label, a Button when clickable, else a Label.

`cargo nextest run -p fe-gpui` passes, including `breakpoint_gutter`,
`gutter_b3` and `gutter_glyph_tests` unchanged. No screenshot golden changes:
no host sets glyphs yet.

## Implementation notes

- **API.** `set_lane_glyphs` also takes `cx: &mut Context<Self>`, as
  `set_breakpoints` does, so setting glyphs draws again. The click type is
  exported as `LaneGlyphClick`. `lane_glyphs()` returns every glyph in the
  host's order (indices match `on_click`'s), rows moved by edits; the
  drawn list keeps the first per row.
- **Reused.** The glyph's slot is `breakpoints::breakpoint_slot`. A press on
  a clickable glyph goes through the breakpoint column's own press/release
  (`press_breakpoint`, `release_breakpoint`, `drag_breakpoint_press` in
  `view/breakpoints.rs`): its pending press is now a `Pressed::Row` or
  `Pressed::Glyph`, so a drag from a glyph still selects past `DRAG_SLOP`.
  The accessibility layer follows `view/lens_targets.rs` (`fe_ui::node`,
  `fe_ui::on_action`, `fe_ui::tooltip_text`), added after the breakpoint
  targets' layer so a glyph's tooltip wins over its row's (GPUI shows the
  last tooltip request). No `click_lane_glyph(row)` test API: the tests
  click the drawn bounds.
- **Colours.** Run and Stop use `debug_frame_arrow`; Bookmark uses the
  editor palette's `cursor`, the accent that `debug_frame_arrow` falls
  back to. No token was added.
- **Shared test helpers (follow-up).** fe-gpui's integration tests have no
  shared support module, and this card's scope is one new test file.
  `tests/lane_glyphs.rs` copies `editor`, `drawn`, the breakpoint host,
  `number_at` and `click` from `tests/breakpoint_gutter.rs:39,62,89,125,151`.
  `tests/gutter_b3.rs:83,87`, `tests/breakpoint_menu_ime.rs:32,55,60` and
  `tests/coverage_gutter.rs:39,57` already hold copies of the same fixtures.
  A follow-up could move them into one `tests/support` module.
