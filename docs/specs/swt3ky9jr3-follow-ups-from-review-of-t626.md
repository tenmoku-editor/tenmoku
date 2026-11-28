---
task_uid: "01m8fwt0dkce1j59swt3ky9jr3"
task: "T767"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T626

Findings of the review of T626 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/tests/hover_callers.rs:157: The delayed None-result regression requested previously remains untested. The empty prepare response is immediate, so it can finish before the initial bounds measurement. Moreover, the completion predicate also succeeds while counting is pending because the placeholder contains no painted caller text. This test can compare two frames without exercising footer removal.
  fix: Delay the empty prepare response, capture bounds while its placeholder footer is present, release the response, explicitly wait for the footer to disappear, then compare placement at the window edges.
  instances: crates/fe-workbench/src/tests/hover_callers.rs:157, crates/fe-workbench/src/tests/hover_callers.rs:176

- F2 medium crates/fe-gpui/src/hover.rs:1125: The preserved origin belongs to HoverPopover globally, rather than to the current card. Neither hiding nor replacing Current clears those bounds. If a new caret hover answers before an intervening empty frame renders, callers_asked becomes true and the new card inherits the previous card's position instead of appearing beside its own symbol.
  fix: Associate the preserved origin with Current, or invalidate cached bounds when replacing the current card. Add a regression that replaces a displayed card at another caret position without rendering an empty frame between them.
  instances: crates/fe-gpui/src/hover.rs:1096, crates/fe-gpui/src/hover.rs:1125

## Implementation notes

- F1: `stays_put_at_the_edge` delays the answer that settles the count (the
  empty prepare response, or the incoming calls), measures the card while the
  `hover-card-footer` placeholder is up, then waits for the footer to go or
  the count to be painted.
- F2: the preserved origin is `Current::drawn_at`; `HoverPopover::bounds` is
  left for pointer hit testing. The regression is
  `hover::host_popover_tests::a_replacing_card_is_placed_at_its_own_caret`.
- Reused the existing `host_popover_tests` fixtures in fe-gpui and the `Lsp`
  harness and `Scripted` delayed replies in fe-workbench.
- Checked by hand: the F2 test fails with the origin taken from
  `HoverPopover::bounds`, and the no-count edge test fails with the origin not
  preserved at all.
