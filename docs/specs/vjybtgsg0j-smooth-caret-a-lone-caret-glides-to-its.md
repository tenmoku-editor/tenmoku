---
task_uid: "01m9944q0gnqsydqvjybtgsg0j"
task: "T861"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-config tests/smooth_caret_setting.rs: editor.smooth_caret defaults to true, false in settings.toml turns it off, and the schema, template and settings reference list it"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui tests/smooth_caret.rs: moving the caret 10 rows down paints its bar at test-clock 0, 40 and 80 ms along ease-out cubic between the old and new bounds (within 1 px), at the target from 80 ms on, and asks for no frames after"
    required: true
    manual: false
  - id: "C3"
    text: "Typing a character, a click, an edit by any command, and a move further than the visible rows put the caret at its target in the same frame; several carets or a non-empty selection never glide"
    required: true
    manual: false
  - id: "C4"
    text: "With editor.smooth_caret off or reduce motion on, every move lands in the same frame and asks for no frames"
    required: true
    manual: false
  - id: "C5"
    text: "A caret move during a glide starts the next glide from the presented position"
    required: true
    manual: false
---

# Smooth caret: a lone caret glides to its new place over motion.fast (80 ms) on moves up to a screen away, editor.smooth_caret on by default; typing, clicks and Reduce Motion place it at once (motion 2, T2119) (Mac T2288)

# Smooth caret (T2119 motion 2)

Parent spec: T2119. USER decision 11-26: on by default, 80 ms.

The caret bar (or vim's block) glides between its old and new places over
`MOTION_FAST` with kiln-ui's motion tween (card "Animated programmatic scroll"),
for caret moves (arrows, word and line moves, vim motions, go to bracket) up to
a screen away. It never glides on an edit, so typing doesn't wait on it, nor on
a click, nor with several carets or a selection. A setting,
`editor.smooth_caret` (default true), turns it off.

The spec's "blink phase resets on each edit" has nothing to act on: the caret
doesn't blink today.

## Implementation notes

- **Setting.** `editor.smooth_caret` (fe-config `EditorSettings`, default
  true; schema, template, l10n and the settings reference regenerated). The
  editor takes it in `EditorView::set_wrap_settings`, which both editor
  makers (fe-workbench `pane.rs`, fe-gpui `pane_item.rs` restore) and
  `apply_settings` (so a reload) already call: neither maker needed a change.
- **Glide.** `view::CaretGlide`, kept by paint: the lone caret the last
  frame painted (its box in the text's coordinates, so it moves with the text
  as the view scrolls, plus its head, buffer version and shape) and the glide
  under way, a reused kiln-ui `Tween` over `MOTION_FAST`. A head that moved
  in the same text and shape glides from where the last frame painted it, so
  a move mid-glide starts from the presented place (C5), if the move is
  within a screen: no more than the text area's width across and its visible
  rows' height up or down. That distance is measured between laid-out
  targets (`PresentedCaret::target`), not from the painted place, so moves
  each within a screen glide however far they add up mid-glide (review 2
  F2), and a move across a long row further than the text area, which
  scrolls the view across, lands at once (review 2 F1). Not gliding, the
  caret is painted at its laid-out bounds exactly. An edit (new version), a press since the
  last frame (`capture_any_mouse_down` sets `pressed`), a shape change, a
  further move, several carets, a selection, a composition, or the setting
  off land at once; reduced motion settles the tween itself, asking for no
  frames (C4). `EditorView::presented_caret` gives the painted bounds, for
  tests and hosts.
- **Carried T850 F3.** `EditorView::reveal_while_wrapping`: a revealing
  glide that ends, or a jump whose glide lands at once (settled, or no scroll
  needed), keeps autoscroll on each frame while rows are still being wrapped,
  after the slice has kept the top's place, until wrapping is done; a later
  scroll ask, the host placing the view, or `stop_glide` (key, click, wheel,
  any other command) ends it. Tests in `tests/scroll_animation.rs`; the
  reduced-motion one failed before the fix (the caret's row went out of
  view on the next slice).
- **Respec.** `tests/scroll_animation.rs` joined the scope: its
  `enter_on_the_last_row_shown_scrolls_at_once` pressed `end enter` in one
  go, and `end` now starts a caret glide whose frame asks for the next, so
  the test lets it settle before `enter`. The F3 tests live there too,
  reusing its `long_rows`/`wrap_then_narrow`/`settle` helpers.
- **Reused.** kiln-ui `Tween`, `MOTION_FAST`, `ease_out_cubic`; the existing
  `Glide`/`stop_glide` plumbing; `EditorView::caret_bounds_at` for test
  targets. fe-gpui integration tests each keep their own
  `editor`/`draw`/`frame` helpers (`tests/scroll_animation.rs:41`, `:76`,
  `:89`; `tests/popover_fade.rs:133`, `:216`; now `tests/smooth_caret.rs:32`,
  `:54`, `:62`): there's no
  shared test-support module for this crate's `tests/`, which would be a
  follow-up outside this card's scope.
