---
task_uid: "01m969d5jf9yn8wnyfmpmbjc4q"
task: "T835"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "closing_brace_hints.rs compares an item's row span against the configured minimum directly, with no clamp to two rows: with the minimum at 0 or 1 a one-row eligible item gets a hint, and with 2 it gets none"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/tests/closing_brace_hints.rs covers the minimum at 0, 1 and 2 on the boundary; cargo nextest run -p fe-workbench closing_brace_hints passes and clippy --all-targets is clean"
    required: true
    manual: false
---

# Follow-ups from review of Mac T1593 (Mac T2369)

Findings of the review of T1593 that don't block the merge (below merge.block_severity):

- F3 low crates/fe-workbench/src/closing_brace_hints.rs:59: The implementation silently clamps the minimum to two rows, although the setting accepts zero and one and the spec requires hints for every eligible item meeting the configured minimum. A one-line function never receives a hint with either value.
  fix: Compare the span against the configured minimum directly and add boundary coverage for zero, one, and two.
  instances: crates/fe-workbench/src/closing_brace_hints.rs:59
