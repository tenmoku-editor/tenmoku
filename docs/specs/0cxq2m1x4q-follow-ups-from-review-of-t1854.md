---
task_uid: "01m8rysx071pekk30cxq2m1x4q"
task: "T2252"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1854

Findings of the review of T1854 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-workbench/src/debug_hover.rs:438: Pending command evaluations still survive dismissal. Escape closes only the editor's popover; it never cancels debug_command or changes the version/selection checked here. A delayed debug.hover or debug.evaluate response therefore opens a popover after the user dismissed it. The added caret-movement test does not cover this outstanding part of F3.
  fix: Connect pending command evaluations to the editor's dismissal lifecycle, using cancellation or a captured request generation invalidated on dismissal. Add a controlled delayed-response test that presses Escape before releasing the response and verifies that no popover appears; also cover edits and overlapping commands.
  instances: crates/fe-workbench/src/debug_hover.rs:438, crates/fe-workbench/src/debug_hover.rs:464
