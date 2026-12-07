---
task_uid: "01m97z99sh6h5aq646wte0j3k2"
task: "T849"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "kiln-ui tests/motion.rs: ease_out_cubic is 0 at 0, 1 at 1 and monotonic; a tween sampled under GPUI test mode's clock at 0, half and full duration gives start, the curve's value and end, reports done and asks for no frame after its duration; with App::reduce_motion its first sample is the end and it asks for no frame"
    required: true
    manual: false
  - id: "C2"
    text: "A running tween asks for a frame on every paint until it ends, not held to the Spinner's 60-a-second pace (tests/motion.rs: frames 8 ms of test-clock time apart each sample a new value), and kiln-ui's existing spinner tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "kiln_platform::screenshots captures settle animations to their final state: a test shows a tween running when Settle::capture draws reads its end value, and cargo build -p kiln-ui (without kiln-platform's test-support feature) still builds"
    required: true
    manual: false
  - id: "C4"
    text: "Tests can keep tweens settled at once unless a test turns motion on, with no app-side switch needed for the app to animate; motion.rs's module docs say how"
    required: true
    manual: false
  - id: "C5"
    text: "docs/design/design-system.md has a Motion section: motion.fast 80 ms, motion.base 150 ms, ease-out cubic, nothing over 200 ms, never animate direct input, layout final on the first frame, Reduce Motion means none"
    required: true
    manual: false
---

# kiln-ui motion: MOTION_FAST 80 ms, MOTION_BASE 150 ms, ease_out_cubic and a test-clock tween that Reduce Motion and screenshot captures settle at once; a Motion section in the design system (motion 1a, T2119) (Mac T2385)

# kiln-ui motion primitives (T2119 motion 1a)

Split from T2285 (motion 1, `l`): this half is the shared primitive and its
rules; the editor's animated scroll is the next card, which depends on this
one. Parent spec: T2119 (motion and feel), rules 1 to 4. Later motion cards
(caret glide, popover fades, docks and toasts, the perf phase) use what this
card adds.

## What

- **kiln-ui `motion` module** (new `kiln/crates/kiln-ui/src/motion.rs`,
  declared and re-exported from `kiln/crates/kiln-ui/src/lib.rs`): tokens
  `MOTION_FAST` 80 ms and `MOTION_BASE` 150 ms, `ease_out_cubic`, a 200 ms
  cap (no tween runs longer), and a small tween from a start value to an end
  value over a duration, sampled from `cx.background_executor().now()` (as
  kiln-ui's `Spinner` paces its frames, so GPUI test mode's clock drives it).
  - With `App::reduce_motion()` its first sample is its end value and it asks
    for no frames.
  - While it runs, each paint asks the window for the next frame; once it has
    reached its end it asks for none. It must not inherit the Spinner's
    60-a-second cap (`FRAME_PERIOD` in `spinner.rs`): the scroll card is
    measured at 120 Hz on ProMotion (T2291).
  - Reuse before writing (AGENTS.md): if the Spinner's frame-request
    plumbing (`draw_again`, the per-window `Paces`) fits with a per-caller
    rate, factor it so both use it rather than writing a second copy;
    `spinner.rs` is in scope for that. Existing spinner tests keep passing
    unchanged.
- **Screenshots settle motion.** A capture by `kiln_platform::screenshots`
  (`Settle::capture`) draws every tween at its end, so no golden depends on
  timing and no golden changes. Note: `kiln_platform::screenshots` is behind
  kiln-platform's `test-support` feature and kiln-ui's normal build doesn't
  enable it, so whatever signal the tween reads (a global, a thread-local
  flag) must be compiled without that feature, e.g. declared in
  kiln-platform outside the `screenshots` module (`lib.rs` is in scope) and
  set by `Settle::capture`. A kiln-ui test of it may need kiln-platform's
  `test-support` feature in kiln-ui's `[dev-dependencies]`
  (`kiln/crates/kiln-ui/Cargo.toml` is in scope; no `Cargo.lock` change is
  expected, as the optional deps are already locked).
- **Design system doc**: a Motion section in `docs/design/design-system.md`
  (beside "Type, spacing and sizes"): `motion.fast` 80 ms, `motion.base`
  150 ms, ease-out cubic, nothing over 200 ms, never animate direct input
  (wheel, trackpad, drags, typing), layout final on the first frame, Reduce
  Motion means no motion.

- **Existing tests elsewhere.** When the scroll card animates jumps, about 17
  fe-gpui test files and fe-workbench's navigation tests that read the scroll
  on the next frame would see the start, because GPUI test mode's clock moves
  only when a test advances it. Give the tween a way for tests to keep
  today's one-frame behaviour without editing those files while the app
  animates by default with no app-side switch (e.g. under kiln-ui's
  `test-support` feature tweens settle at once unless a test turns motion
  on), and document it in motion.rs. The scroll card relies on it.

No fe-* crate changes here: nothing in the app animates yet.

## Out

The editor's animated scroll (next card), caret glide, popover fades, docks
and toasts (their own cards).

## Implementation notes

- Reused GPUI's `Window::request_animation_frame` for a tween's frames. The
  Spinner's `draw_again`/`Paces` exists only to cap the rate, which a tween
  must not have, so `spinner.rs` is unchanged.
- The screenshot signal is `kiln_platform::SettleMotion`, set by
  `Settle::capture` for its draws.
- Tests: with kiln-ui's `test-support` feature tweens are settled unless
  `set_motion(true, cx)`. fe-gpui and fe-workbench already enable it in their
  dev-dependencies, so the scroll card needs no change there.
