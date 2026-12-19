---
task_uid: "01ma37zahxsrw7nfj6yqy3d3y9"
task: "T2566"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "modal_under::a_modal_kept_under_is_drawn_and_returns (kiln-shell it) passes: B shown over A whose stays_under(B) is true leaves A drawn and not dismissed (no DismissEvent, no Dismissed(A)); hiding B makes A active with focus back where it was in A"
    required: true
    manual: false
  - id: "C2"
    text: "modal::one_modal_at_a_time passes unchanged, and modal_under::a_modal_not_kept_under_is_dismissed passes (default stays_under false)"
    required: true
    manual: false
  - id: "C3"
    text: "tests::remote_connect_prompt::the_sheet_is_drawn_under_the_sign_in_prompt passes: during Connecting a real askpass sign-in shows the CredentialPrompt over the still-drawn sheet reading Waiting for you to sign in to neon; answering it leaves the sheet active, focus in its Connecting body"
    required: true
    manual: false
  - id: "C4"
    text: "tests::remote_connect_prompt::the_command_palette_still_closes_the_sheet passes, and tests::remote_connect (host_step, connecting_lines, esc_cancels_the_connect) passes unchanged"
    required: true
    manual: false
---

# The Open Remote sheet stays drawn under the ssh sign-in prompt and is active again when it closes: kiln-shell's modal layer keeps a modal under another

## Problem

T2538 (Open Remote 3) criterion C2 was narrowed (review F1/F6, lead option c): the design (docs/designs/
remote-development.md § 2.2, design-system.md "The Open Remote sheet") has the connect sheet stay visible,
reading "Waiting for you to sign in to neon", while ssh's sign-in prompt is up. Today kiln-shell's
`ModalLayer` holds one modal (`kiln/crates/kiln-shell/src/modal.rs`: `show_modal` calls `dismiss_modal`
on any other active modal), so `git_askpass.rs`'s `CredentialPrompt` (`GIT_ASKPASS`) dismisses the sheet:
`ConnectSheet`'s `ModalView::dismiss` (`crates/fe-workbench/src/remote_connect.rs:360`) marks it `hidden`
and it is shown again on `ModalEvent::Dismissed(GIT_ASKPASS)` (:400). The sheet vanishes during the prompt.

## Change

Extend the modal layer rather than stacking in the app (AGENTS.md: extend the shared component):

- `ModalView` gains `fn stays_under(&self, over: ModalId) -> bool { false }`. When `show_modal` shows a
  modal over an active one whose `stays_under(id)` is true, that one is kept under it instead of dismissed:
  no `DismissEvent`, no `ModalEvent::Dismissed`, its subscriptions kept. At most one modal is under.
- `Render` draws the one under, then the active one; the one under is occluded (takes no clicks or hover)
  while covered. Its blur while covered doesn't hide it.
- When the active modal hides (dismissed or left), the one under is active again (`modal()` returns it,
  `ModalEvent::Shown` for it) and focus goes back where it was in it, not to the layer's fallback.
  `dismiss_modal` acts on the active one only. With `stays_under` false, behaviour is as today.
- `ConnectSheet` implements `stays_under(over) == (over == GIT_ASKPASS)`; drop the prompt branch of its
  `dismiss` and the `Dismissed(GIT_ASKPASS)` re-show subscription (window reactivation re-show stays).
  Any other modal (the command palette) still closes the sheet, as now.
- No change to `git_askpass.rs` (T2072 holds it). Esc on the prompt still cancels the dial and closes the
  sheet (`Report::SignInCancelled`, as T2538 built).

## Implementation notes

- Extended `ModalLayer` (`kiln/crates/kiln-shell/src/modal.rs`) with
  `ModalView::stays_under`. Between the modal under and the active one an
  `occlude` cover takes the mouse, so while a modal is under, a click outside
  the one over it goes nowhere (the sheet's own scrim already did that).
- `show_modal` of the entity that is under takes it out from under first, and
  then treats the active one as usual.
- `ConnectSheet`'s `hidden` flag: nothing sets it now that the prompt branch of
  `dismiss` is gone, so the window-reactivation re-show (`show_again`, kept as
  the spec says) does nothing. A follow-up could remove both.
- Tests reuse `tests::remote_connect::{wait, when, cancel_waiting}` and
  `super::open`. Small copies, their homes being outside this scope:
  `window`/`modal` of `crates/fe-workbench/src/tests/remote_connect.rs:49,139`
  and the sign-in request at `:178` (in `tests/remote_connect_prompt.rs`);
  the modal host fixture of `kiln/crates/kiln-shell/tests/modal.rs:49` (in
  `tests/modal_under.rs`).
