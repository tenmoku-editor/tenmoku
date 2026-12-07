---
task_uid: "01m9945fky1c9cxq5wggpdqgv8"
task: "T862"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui tests/popover_fade.rs: the completion menu, a hover popover and signature help each draw at their settled bounds on the first frame, with opacity rising along ease-out cubic at test-clock 0, 40 and 80 ms to 1"
    required: true
    manual: false
  - id: "C2"
    text: "Refiltering the completion menu as the user types, moving its selection, and signature help changing parameter don't fade again (opacity 1 on the next frame)"
    required: true
    manual: false
  - id: "C3"
    text: "Dismissal (Escape, typing past the word, the caret leaving) removes a popover on the next frame"
    required: true
    manual: false
  - id: "C4"
    text: "Keys typed during a fade reach the menu or editor as today: Enter 20 ms after the menu opens accepts its first item"
    required: true
    manual: false
  - id: "C5"
    text: "With reduce motion on, each popover is at opacity 1 on its first frame and asks for no frames"
    required: true
    manual: false
---

# Completion, hover and signature help fade in over motion.fast (80 ms) at their final place; updates while shown and dismissal are instant (motion 3, T2119) (Mac T2289)

# Popover fade-in (T2119 motion 3)

Parent spec: T2119, rules 2 to 4. Completion, hover and signature help appear
and vanish in one frame today. Each fades in over `MOTION_FAST` with kiln-ui's
motion tween. Layout is final on the first frame: only opacity changes, so
nothing moves. Updating a popover that's already shown doesn't restart the
fade, and closing one is instant. Input is never held back.

## Implementation notes

- **Reused:** kiln-ui's `Tween`, `MOTION_FAST` and its settled switch
  (`kiln/crates/kiln-ui/src/motion.rs`) for the curve, the frame requests
  and reduced motion; nothing in fe-gpui eases or loops. The three popovers
  share one small wrapper, `hover::Fade` (an `Option<Tween>` started on the
  first frame that draws the popover) and `hover::faded`, beside the other
  popover helpers they already share (`float_shadow`, `markdown_blocks`).
- **Only opacity changes:** each popover's root gets GPUI's `opacity` style
  while below 1 (untouched once opaque, so settled tests and screenshot
  goldens draw exactly as before); its layout is the one it settles at.
  Signature help is laid out to decide its side and height, then, while it
  fades, built again at its opacity and laid out the same.
- **What keeps a fade, what drops it:** the fade lives with the popover's
  state: the completion `Menu` (kept by refiltering, selection moves, new
  answers; carried across the close-and-ask-again `sync_completion` makes
  when the word is cut back past where it was asked, and across vim's
  keyword menu being rebuilt each frame), the hover `Current` (carried to
  the card that replaces it while it stays shown, the diagnostics' keep
  path), and `SignaturePopover` (reset by `clear_signature_help`). Closing
  drops the state, so dismissal is instant and a reopened popover fades in.
  A hover card for another word, after the last one hid, is a new card and
  fades in.
- **Input:** nothing waits on the fade; keys and the pointer reach the
  popovers as before (`enter_mid_fade_accepts_the_first_item`).
- **Observing it:** `EditorView::completion_drawn`, `hover_popover_drawn`
  and `signature_help_drawn` give each popover's bounds and opacity as the
  last frame drew it, for `tests/popover_fade.rs` (which turns motion on
  with `fe_ui::set_motion`).
