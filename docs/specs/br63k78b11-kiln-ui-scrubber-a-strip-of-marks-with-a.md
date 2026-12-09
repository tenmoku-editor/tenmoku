---
task_uid: "01m9cd6v537xcwb5br63k78b11"
task: "T2430"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui tests click_selects_nearest_mark and drag_reports_each_mark_once pass: a drag from mark 0 to 4 reports 1, 2, 3, 4 once each"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-ui test keys_step_and_jump passes: Right, Right, Left, End, Home report 1, 2, 1, 4, 0"
    required: true
    manual: false
  - id: "C3"
    text: "kiln-ui test slider_node_names_the_mark passes: one Role::Slider node named by the scrubber, value the index, value text the mark's label; an increment action steps"
    required: true
    manual: false
  - id: "C4"
    text: "kiln-ui test single_mark_ignores_input passes; cargo nextest run -p kiln-ui and cargo clippy --workspace in kiln/ pass"
    required: true
    manual: false
---

# kiln-ui Scrubber: a strip of marks with a draggable handle that snaps to them, arrow and Home/End keys, tooltips, and a slider for screen readers

# kiln-ui Scrubber: a strip of marks with a draggable handle, keys and a slider for screen readers

Part 1 of the file timeline (user request 2026-12-09, design: design-timeline.md).
The timeline needs a horizontal strip of points in time that a handle is dragged
across. kiln-ui has nothing like it (the segmented control picks among a few
labelled options; the minimap slider is an editor element; the build timeline
draws bars), so this card adds the primitive, `Scrubber`, in kiln-ui where UI
primitives go. Nothing uses it yet, so it lands alone with no visible change.

## What to build

`kiln/crates/kiln-ui/src/scrubber.rs` (new), exported from `lib.rs`:

```rust
pub struct ScrubberMark {
    pub style: usize,            // index into the scrubber's styles
    pub label: SharedString,     // accessible name, and the tooltip's text
    pub group: Option<SharedString>, // a label drawn under the first mark of a run (a day)
}
pub struct ScrubberStyle { pub icon: Option<Icon>, pub color: Hsla, pub height: Pixels }
pub struct Scrubber { /* id, name, marks, styles, selected, focus, on_change */ }
impl Scrubber {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>,
               marks: Vec<ScrubberMark>, styles: Vec<ScrubberStyle>, selected: usize) -> Self;
    pub fn on_change(self, f: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self;
    pub fn track_focus(self, focus: &FocusHandle) -> Self;
}
```

- **Layout**: a 32 px high strip (`roles::height::CONTROL` + label row), marks
  spaced evenly across the width minus a 12 px inset each side; each mark a
  vertical tick of its style's height in its colour, with its icon (12 px) above
  when it has one; group labels in `UI_SMALL`, `text.muted`, under the first mark
  of their run; the selected mark's handle a 2 px `accent` bar the strip's height
  with a 10 px knob. Colours from `cx.theme()` tokens only (design-language.md);
  the caller's style colours are tokens it reads.
- **Pointer**: mouse down on the strip selects the nearest mark and starts a drag;
  moving while held selects the nearest mark under the pointer (reporting each
  change once); releasing ends it. Hovering a mark shows a kiln-ui `Tooltip` with
  its label after GPUI's delay.
- **Keys** (when focused): Left/Right one mark, Home/End first/last, PageUp/
  PageDown ten marks; each reports `on_change`. The focus ring is the controls'
  (`controls::focus_ring` / `with_key_focus`).
- **Accessibility**: one node, `Role::Slider`, named by `name`, numeric value the
  selected index, min 0, max `marks.len() - 1`, value text the selected mark's
  label; increment/decrement actions step, as Right/Left do.
- With fewer than two marks, it draws the one mark and ignores drags and keys.

## Files

- `kiln/crates/kiln-ui/src/scrubber.rs` (new)
- `kiln/crates/kiln-ui/src/lib.rs`
- `kiln/crates/kiln-ui/src/tests/scrubber.rs` (new), `kiln/crates/kiln-ui/src/tests/mod.rs`
- `docs/design-language.md` (one row: the scrubber's 32 px height in "Row and bar heights")

## Precedent

T2155 (641655ad0): kiln-ui `PopupMenu`, a stateful primitive with its own keys and
tests in `src/tests/popup_menu.rs`. T1518 (bebcac80d): `SegmentedControl` and the
controls' focus ring and a11y nodes (`segmented.rs:180-218`).

## Reuse

`Tooltip`, `Icon`, `controls::{key_focus, with_key_focus}`, `ActiveTheme`/`Tokens`,
the a11y node helpers `segmented.rs` uses. Don't add another focus ring or tooltip.
Remember kiln is its own workspace: `cargo clippy --workspace` in `kiln/`.

## Tests (`kiln/crates/kiln-ui/src/tests/scrubber.rs`)

- `click_selects_nearest_mark`: 5 marks across 400 px; a click at x=210 reports 2.
- `drag_reports_each_mark_once`: dragging from mark 0 to mark 4 reports 1, 2, 3, 4
  in order and nothing twice.
- `keys_step_and_jump`: Right, Right, Left, End, Home report 1, 2, 1, 4, 0.
- `slider_node_names_the_mark`: the a11y node is a slider named by `name`, value 2,
  value text mark 2's label; an increment action reports 3.
- `single_mark_ignores_input`: one mark, keys and a drag report nothing.

`cargo nextest run -p kiln-ui` (in `kiln/`) passes with the other tests unchanged.

## Implementation notes

- Reused: `controls::{Control, key_focus, with_key_focus, name_tooltip}` (focus ring,
  click-keeps-focus, the kiln-ui `Tooltip` per mark), `a11y::{node_with, on_action}`
  (the slider node with `States.value` for the value text; Increment/Decrement),
  `nav::nav_key` for Home/End/PageUp/PageDown and Left/Right (`up`/`down` are
  dropped: the strip is horizontal), `ActiveTheme` tokens, `UI_SMALL`, and the
  scrollbar's canvas pattern (`scroll_area.rs:scrollbar`) for the press and drag.
- Height: the spec's "`roles::height::CONTROL` + label row" doesn't add up to 32
  with a `UI_SMALL` (14 px line) row, so the 32 px `SCRUBBER_HEIGHT` is an 18 px
  band of marks over a 14 px label row; design-language.md says so.
- A press or drag reports only a change from the mark last reported, kept in
  keyed state between frames, so a drag reports each mark once. With fewer than
  two marks no input listeners are attached; it stays a tab stop and a slider node.
- Group labels are drawn under a mark whose `group` is `Some` and differs from the
  previous mark's, so a caller may set the group on every mark of a run or only
  the first. A mark whose `style` index is out of range draws an 8 px `text.muted` tick.
- Review round 1: a drag move that jumps several marks reports each one it crosses
  in order (`marks_crossed`), tested with single sparse moves both ways
  (`a_fast_drag_reports_every_mark_it_crosses`). A mark with an icon has its tick
  cut to what the 18 px band leaves under the 12 px icon and 1 px gap (5 px), so
  nothing draws outside the strip; `mark_layout` is what renders and what
  `icons_stay_in_the_marks_band` checks. New debug selectors would need entries in
  `l10n-allow.toml` (outside this card's scope), so the geometry is checked on the
  layout function rather than drawn bounds.
