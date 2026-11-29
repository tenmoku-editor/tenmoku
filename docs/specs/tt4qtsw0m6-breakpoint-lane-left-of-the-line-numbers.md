---
task_uid: "01m7j1ht722z3hg4tt4qtsw0m6"
task: "T1894"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A fe-gpui test shows a row with a breakpoint, one with the current-frame arrow and one with both still drawing their line numbers, the glyphs centred in a 16 px lane left of the numbers"
    required: true
    manual: false
  - id: "C2"
    text: "gutter_b3.rs pins the gutter at 97 px at 13 px code, scaling with the font as before"
    required: true
    manual: false
  - id: "C3"
    text: "A click on a row's lane or its line number toggles its breakpoint, and the right-click menu opens there, as before"
    required: true
    manual: false
  - id: "C4"
    text: "The design system's Debugger and Gutter sections and the D0 decision file describe the lane; fe-workbench's debug gutter tests, goldens and audit probes pass at the new geometry"
    required: true
    manual: false
  - id: "C5"
    text: "On the Mac, the debug_gutter audit scene renders in Yohen and Hakuji with the lane, its probes passing (recorded in the decision file)"
    required: true
    manual: false
---

# Breakpoint lane left of the line numbers so numbers never hide: gutter 81 → 97 px, arrow over the dot (debugger D6 amendment)

# A breakpoint lane left of the line numbers: numbers never hide (gutter 81 → 97 px)

## Problem

Since D6 (T1849), a row with a breakpoint or a frame arrow draws no line
number: B3 pins the gutter at 81 px (`crates/fe-gpui/tests/gutter_b3.rs`),
so D0 (`docs/decisions/skgc7fe5z9-debugger-design.md`, "Breakpoints over
the line numbers") put the glyphs in two slots inside the number column
(`GUTTER_BREAKPOINT_X` 14, `GUTTER_FRAME_X` 29) and dropped the number.
In use (the user, 2026-11-16, a Go file with a breakpoint on line 34) the
missing number reads as a bug: "Adding a breakpoint hides the line number.
We need to add some more gutter space."

## The user's ruling (2026-11-16)

One 16 px lane, always present, left of the line numbers, as VS Code's
glyph margin: the gutter goes from 81 to 97 px at 13 px code and scales
with the code size as its other columns do. The breakpoint glyph (dot,
ring, grey dot; later the conditional bar and the logpoint diamond) is
centred in the lane. The frame arrows (filled for the current frame,
outlined for a selected caller) draw in the same lane, over the
breakpoint's glyph on a row that has both. Line numbers always draw.
Considered and not chosen: two lanes (breakpoint, then arrow) at 111 px;
a lane only in projects with breakpoints or a debug configuration.

## What to build

- fe-display's `Gutter` (`crates/fe-display/src/layout.rs`): a breakpoint
  lane column before the numbers, in the gutter's width.
- fe-gpui (`crates/fe-gpui/src/element.rs`): draw breakpoint glyphs and
  frame arrows in the lane, the arrow over the dot; stop hiding the
  number (the branch around line 1874); move the click target, the hover
  tile and the right-click menu to the lane plus the number column, so a
  click on a row's number still toggles its breakpoint; replace
  `GUTTER_BREAKPOINT_X`/`GUTTER_FRAME_X` with the lane's constant.
- The design system's Debugger section ("Breakpoints over the line
  numbers", the state table, Click target, Hover, Sizes) and Editor →
  Gutter (81 → 97 px), and an amendment in the D0 decision file.
- Tests that pin the geometry: `gutter_b3.rs` (81 px), `breakpoint_gutter.rs`,
  fe-workbench's gutter/debug tests (`tests/debug_gutter*`), goldens
  (`workbench.png` and any editor golden), and audit probes that sit on the
  gutter or the text's left edge (debug_gutter, debug_toolbar, others in
  `examples/screenshots/audit/`).

## Not in this card

Conditional/logpoint glyphs (D17), inline values (D18).

Platform: Mac (a look check of the gutter in Yohen and Hakuji).

## Implementation notes

- **Layout.** fe-display's `Gutter` has a `breakpoint_lane` width, counted
  in `Gutter::width`, and `Frame::breakpoint_lane` is its rect, right of any
  annotation column and left of the numbers. `Gutter::ems` keeps no lane
  (0), so no em-based fe-display test moved. New tests are in
  `layout/breakpoint_lane_tests.rs`. fe-gpui's `gutter_columns` sets it to
  `GUTTER_LANE` (16 px at 13 px code, scaled and rounded like the other
  columns), so every gutter is 97 px.
- **Drawing.** `view/breakpoints.rs` has a `lane_slot` that centres a glyph in
  the lane, used by `breakpoint_slot` and `frame_slot`. It replaces the
  `COLUMN`, `BREAKPOINT_X` and `FRAME_X` constants (the spec calls them
  `GUTTER_BREAKPOINT_X` and `GUTTER_FRAME_X`). The number-hiding branch in
  `element.rs` is gone. `number_column`, the click target that the right-click
  menu and accessibility nodes also use, now starts at the lane. The hover
  tile covers the lane and the number (58 × 16 px).
- **Addition: the arrow's cut.** Yohen's accent on shinsha is 1.05:1, and
  Hakuji's is 1.41:1. An arrow simply painted over a dot would merge into a
  blob. So over a breakpoint, the arrow is first stroked in the row's ground:
  the editor, then the cursor line, then the hover tile over that.
  `DrawnBreakpoint::cut` records the ground, and `GUTTER_ARROW_CUT` (1 px) is
  an fe-gpui gutter constant, because kiln-ui's `glyph` roles are out of
  scope. This is recorded in the design system and the D0 amendment.
- **Test API.** `DrawnGutter::lane` is new. `columns` keeps its six entries
  (inset, numbers, dot, fold, bar, gap), so `coverage_gutter.rs`, which is
  out of scope, doesn't change.
- **Reused:** the `drawn_gutter` test API, the existing `number_at` helpers,
  the audit runner's `EditorProbe`, and the existing `fold_hover` tile colour.
  Nothing was copied.
- **Carried findings** (T1849 F11, F12, F15, F16): T1881 already fixed all
  four (f1079c63f). There is `frames_after_save.rs` and
  `pending_verification.rs` under `tests/debug_gutter/`, and the a11y Click
  goes through the node in `view/breakpoints_tests.rs`. This card doesn't
  touch `debug_gutter.rs`.
- **Goldens.** 16 fe-gpui goldens changed, all of which draw a gutter
  (`inline_diagnostics_overhang` has none). In fe-workbench, `workbench`,
  `markdown_*` and `plugin_panel*` changed. `setup_wizard_*` and
  `file_icons_*` passed as they were and were restored after
  `UPDATE_SCREENSHOTS` rewrote them.
- **Audit.** `debug_gutter` passes in both themes with new probes, and its
  check now also fails if a marked row draws no number. `debug_toolbar`'s
  probes are on the toolbar, which doesn't move. The only failure in the
  91-capture run is `inbox` (621, 403), which is drift from main
  (d30e9208d, 3ae30d086). Nothing there reads the gutter, and the file is
  out of scope.
- **Left as they were (out of scope):** doc comments in `view.rs` (line 113)
  and `lib.rs` (line 319) still say "over the line numbers".
