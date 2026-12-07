---
task_uid: "01m97zap9c08fmmqtr5wjt9x35"
task: "T850"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui tests/scroll_animation.rs: in a 10k-line buffer, select_and_reveal of row 5000 moves scroll.y over 150 ms of test-clock time; frames at 0, 50, 100 and 150 ms follow ease-out cubic within 1 px, the last equals the target the instant scroll reaches today, and no frame is asked for afterwards; the easing and frame requests come from kiln-ui's motion tween, not a copy in fe-gpui"
    required: true
    manual: false
  - id: "C2"
    text: "Same file: page down, vim gg and zz, and find next to an offscreen match each animate (scroll.y after the first frame strictly between start and target)"
    required: true
    manual: false
  - id: "C3"
    text: "Wheel scrolling, typing (including Enter on the last visible row) and pasting 100 lines move the view in the same frame, with no animation"
    required: true
    manual: false
  - id: "C4"
    text: "With reduce motion on, a jump reaches its target on the next frame and asks for no more frames"
    required: true
    manual: false
  - id: "C5"
    text: "A key press, click or wheel event mid-animation ends it at the presented position, and a second jump mid-animation starts from the presented position"
    required: true
    manual: false
  - id: "C6"
    text: "Every existing fe-gpui and fe-workbench test passes with no existing test file changed (git diff main touches no existing *_tests.rs or tests/ file)"
    required: true
    manual: false
---

# Animated programmatic scroll: go to definition, search results, page keys and vim jumps glide over motion.base (150 ms, ease-out cubic) on kiln-ui's tween; wheel, trackpad and drags stay 1:1 (motion 1b, T2119) (Mac T2386)

# Animated programmatic scroll (T2119 motion 1b)

Split from T2285 (motion 1, `l`). Depends on the kiln-ui motion card (motion
1a), which adds `MOTION_BASE`, `ease_out_cubic`, the test-clock tween that
Reduce Motion and screenshot captures settle at once, and the design system's
Motion rules. Use that tween; don't write an easing or a frame loop here.

Today every scroll the app makes lands in one frame (`EditorView::scroll`,
set in `element.rs` prepaint by autoscroll or `scroll_to_top_row`; vim
scrolls reach it through `commands.rs`'s `SCROLLED` / `pin_top_row`).

## What

- **Animated**: a scroll the app makes for a command animates from the
  presented scroll to the target over `MOTION_BASE`: go to definition and
  other `select_and_reveal` jumps, find next/previous, page up/down, go to
  line, a sticky header click, vim `gg` `G` `zz` `zt` `zb` `<C-d>` `<C-u>`
  `<C-f>` `<C-b>`. Frames in between lay out at the animated scroll
  (autoscroll off), so sticky scroll, the minimap's slider and hover follow
  it.
- **Never animated**: wheel, trackpad, scrollbar and minimap drags;
  autoscroll after an edit (typing, Enter at the bottom, paste); a scroll of
  one row (`<C-e>`, `<C-y>`). Any key press, click or wheel during an
  animation ends it where it is; a second jump starts from the presented
  position.
- fe-gpui takes kiln-ui as a direct dependency for the tween
  (`crates/fe-gpui/Cargo.toml`, `Cargo.lock`); the workspace already
  declares `kiln-ui`.
- The tests read the presented scroll through public API on `EditorView`
  (add a small accessor if none exists).
- **Existing tests stay as they are.** About 17 in-crate test files under
  `crates/fe-gpui/src/**/*_tests.rs` (vim/scroll_tests.rs,
  find_tests/scroll_tests.rs, sticky_scroll_click_tests.rs, scroll_off_tests.rs,
  the minimap tests, ...) and fe-workbench's navigation tests read the scroll
  on the frame after a jump, and GPUI test mode's clock only moves when a test
  advances it, so a naive animation leaves them at the start. They must pass
  with no test file changed: use the motion card's switch that keeps tweens
  settled in tests unless a test turns motion on (tests/scroll_animation.rs
  turns it on; fe-gpui's `[dev-dependencies]` may need kiln-ui's
  `test-support`). Say what you did in Implementation notes. If it
  can't be done without editing those files or reaching outside this scope,
  block and ask (`rgt task block --note`) rather than editing them.
- Screenshot goldens don't change (captures settle tweens, from motion 1a).
  The lead runs the fe-gpui and fe-workbench screenshot examples on the Mac
  before merging.

## Out

Terminal and list scrolls follow the hand or the selection and stay as they
are. The caret glide is its own card.

## Implementation notes

- **Reused:** kiln-ui's `Tween`, `MOTION_BASE` and its settled switch
  (`kiln/crates/kiln-ui/src/motion.rs`) for the easing and the frame
  requests; nothing in fe-gpui eases or loops. fe-gpui already depends on
  kiln-ui directly, under the workspace alias `fe-ui`
  (`Cargo.toml`: `fe-ui = { package = "kiln-ui", ... }`), so
  `crates/fe-gpui/Cargo.toml` and `Cargo.lock` are unchanged.
- **Existing tests unchanged:** fe-gpui's and fe-workbench's
  `[dev-dependencies]` already enable `fe-ui`'s `test-support`, so tweens
  are settled in their tests: a glide's first sample is its end and the
  frame lays out exactly as before. `tests/scroll_animation.rs` turns motion
  on with `fe_ui::set_motion(true, cx)`. fe-chat-view, fe-markdown-view and
  fastedit don't enable it themselves; the gate tests affected packages in
  one nextest run, where the feature unifies.
- **How it works** (`view.rs` `Glide`, `glide_scroll`, `stop_glide`;
  `element.rs` prepaint): a jump marks `glide_from`, the scroll as
  presented. The next prepaint lays the frame out as today (autoscroll, a
  vim top row, a sticky header's reveal), takes that scroll as the target,
  and if it differs at all starts a `Glide`: a kiln-ui `Tween` from 0 to 1
  over `MOTION_BASE` for its progress (curve and frame requests), between
  the two scrolls. The frame is laid out again at its first sample. Later
  frames lay out at the sample with autoscroll off, so sticky scroll, the
  minimap and hover follow; the last frame is the target exactly, and the
  tween then asks for no frame.
- **Who glides** (review round 1, F1/F4): `commands.rs` `glides`: the page
  keys (`editor.page_up`/`page_down` and their `select_` forms), vim's
  `vim.move` to `document_start`/`document_end` (`gg`, `G`) and
  `search_next`/`search_previous` (`n`, `N`), and `vim.scroll` but for
  `line_down`/`line_up` (`<C-e>`, `<C-y>`). Also `select_and_reveal` (go to
  definition, go to line, find next/previous, search results) and
  `reveal_sticky_header`, kept across frames while the header waits for a
  parse. No distance threshold: any scroll they make glides, a fraction
  of a row too. `find_from` (the find bar's query as typed) and vim's
  search line preview don't.
- **Everything else ends a glide** where it's presented, and its own scroll
  lands at once: any other command (`dispatched` calls `stop_glide`, which
  also drops a request not yet started), so a cursor key mid-glide reveals
  the caret at once; a mouse press (`capture_any_mouse_down`, before the
  press's own handlers, so a sticky header click still glides), the wheel,
  an unbound key (`capture_key_down`). GPUI runs a bound key's command
  before the key listeners, so a key whose own command asked for a glide
  leaves it (`glide_keyed`, cleared each frame); vim keys dispatch after
  them. A glide whose presented scroll was moved since (host
  `set_scroll_top`, scrollbar or minimap drag) ends, and a request the host
  placed the view after (`host_top_holds`) is dropped. An edit since the
  last frame (`FrameLayout::version`) scrolls at once: typing, Enter,
  paste.
- **A key never comes before a jump's first frame:** GPUI draws a dirty
  window before dispatching a key (`Window::dispatch_key_event`,
  gpui-pre 0.3.9 `window.rs:6010`), so by then the glide has started at the
  presented scroll and the key ends it there (`a_key_ends_a_glide_where_it_is`).
  A mouse press can come first; it drops the request
  (`a_minimap_press_before_a_jumps_first_frame_scrolls_at_once`).
- **Rows still being wrapped** (F3): the frame keeps its top on the char
  there through each wrap slice; a glide's ends and a pending request's
  start are held the same way (`element.rs` `WrapAnchor`, the same
  arithmetic as the top's). A glide to a revealed caret whose ends a wrap
  moved autoscrolls on its last frame, which brings the caret back into
  view if the rows between moved it.
- vim.rs needed no change: every vim key reaches `dispatched`.
