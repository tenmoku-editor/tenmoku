---
task_uid: "01m9945gsd3wq97wj7a9x95tr1"
task: "T863"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-shell tests/dock_open_motion.rs: opening a left, right or bottom dock lays it and the centre out at their final bounds on the first frame; the dock's content goes from opacity 0 and 8 px toward its edge to opacity 1 in place along ease-out cubic over 150 ms of test-clock time"
    required: true
    manual: false
  - id: "C2"
    text: "Closing a dock removes it on the next frame; dragging its edge resizes it 1:1; focus moves into an opened dock at once and keys typed during the fade reach it"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests/toast_motion.rs: a new toast slides up 8 px and fades in over 150 ms; a dismissed or expired toast fades out over 80 ms and the toasts left move to their places on the next frame"
    required: true
    manual: false
  - id: "C4"
    text: "With reduce motion on, docks and toasts are in their final state on their first frame and ask for no frames"
    required: true
    manual: false
  - id: "C5"
    text: "Review t3srbf F4: a fading toast draws its inert copy from the expanded-menu state captured with its last-drawn entry, so opening another toast's More menu during the fade doesn't collapse or reflow the leaving toast; tested in tests/toast_motion.rs"
    required: true
    manual: false
  - id: "C6"
    text: "Review t3srbf F5: opening a bottom dock (also in split docks, where the rail sits in the animated groups row) keeps the rail, visible while the dock was closed, at its final position and opacity, and animates only the newly opened content; tested in kiln-shell tests/dock_open_motion.rs"
    required: true
    manual: false
---

# Docks fade and slide their content in over motion.base (150 ms) at their final size; toasts slide in and fade out; closing a dock and resizing it stay instant (motion 4, T2119) (Mac T2290)

# Docks and toasts (T2119 motion 4)

Parent spec: T2119, rules 2 to 5. Rule 5 (layout final on the first frame)
means a dock doesn't grow open: it takes its final width at once, so the
editor beside it rewraps only once. Only its content fades and slides in, over
`MOTION_BASE`. Closing a dock is instant. A toast is an overlay, so it slides
in and fades out over `MOTION_FAST`. All of it uses kiln-ui's motion tween and
is skipped with Reduce Motion.

## Implementation notes

- Reused kiln-ui's motion (`Tween`, `MOTION_BASE`, `MOTION_FAST`,
  `ease_out_cubic`, `set_motion`) for both; Reduce Motion, screenshot
  captures and `test-support` settle them there, so nothing here checks
  them itself.
- Docks (`kiln-shell/src/dock.rs`): `DockState::show` and `set_visible`
  mark a hidden→shown change (`opening`); the first `render` that draws the
  column starts the tween. `DockState::render` has no window, so the content
  is wrapped in an `Arriving` `RenderOnce` (as `Landmark` already is) that
  samples the tween and applies `relative()` + `left`/`top` and `opacity`:
  a relative offset moves the drawing without changing the layout, so the
  column and the centre are at their final bounds from the first frame.
  Each column child is wrapped in place (the title row and the panel, or a
  tabbed dock's group cell's two), so `DrawnDock`'s item indices are as
  they were. Review round 3 (F5, C6): a bottom dock's rail, drawn while
  it was closed, stays put, so there the title row isn't wrapped, only
  what it holds beside the rail (heading and controls, or the tabs); a
  split dock's `groups_row` (`dock/groups.rs`, scope widened for it) takes
  the `Arrival` and wraps each group's strip and panel, leaving the rail
  and the groups' frames. Closing clears the tween;
  `restore` puts a layout back with none. `DrawnDock::content_opacity`
  records the opacity drawn, for tests; `ARRIVAL_OFFSET` (8 px) is public.
- Toasts (`fe-workbench/src/toast.rs`): the layer diffs the toasts shown
  against those the last frame drew (`follow_shown`, at render), so every
  way a toast goes (close, action, answer, expiry, dismiss all, inbox) fades
  it out, and every way one shows (pushed, a waiting one filling a place)
  slides it in. A gone toast fades out from the opacity and the place the
  last frame drew it at (scrolled, and still offset if it was arriving), in
  a box with the column's bounds of that frame (`overflow_hidden`), so it's
  clipped as the column's scroll clipped it however the column has changed
  since. The box sits in a frame around the column, outside its clip and
  layout. The card is drawn from an inert copy (`Entry::inert` /
  `Choices::inert`, so its reply still gets its answer of none at once) at
  its last size, as a picture of itself: no a11y node, focus or hover, and
  its buttons drawn with kiln-ui's new `IconButton::inert` /
  `Button::inert`, which keep a control's look and layout but make no a11y
  node and take no focus, hover, tooltip or click (scope widened to
  kiln-ui/src/icon_button.rs, controls.rs and tests/b3_controls.rs for it).
  Review round 3 (F4, C5): the last frame's `Drawn` keeps whether each
  toast's More menu was open, the `Leaving` copy carries it, and
  `render_toast` takes it rather than reading the layer's `more`, so
  another toast's menu opening mid-fade leaves the fading one as drawn.
  `Workbench::ask_in_toast` (doc-hidden) lets tests outside the crate show
  a question toast with a More menu.
  An arriving toast is moved at prepaint (`Shifted`,
  `Window::with_element_offset`),
  not by a relative inset: an inset counts toward the column's scroll
  extent, and `scroll_to_bottom` then lifted every toast by the offset.
  While one arrives the column gets `pb(8)` (and 8 px more `max_h`), so its
  scroll clip reaches below the newest toast, and `Placed` puts it that
  much lower (`ToastLayer::overhang`), leaving the toasts where they were.
  `Workbench::drawn_toasts` (doc-hidden, as `grammar_prompt_toasts`) gives
  tests each drawn toast's message and opacity.
- C3 says a toast fades in over 150 ms (`motion.base`); the spec body's
  "over `MOTION_FAST`" is taken as the fade-out, as C3 has it.
- Shared-home follow-up: the 8 px travel is `kiln_shell::dock::ARRIVAL_OFFSET`
  (kiln-shell/src/dock.rs) and `SLIDE` (fe-workbench/src/toast.rs); a
  `motion` distance token in kiln-ui (outside this card's scope) could hold
  both.
