---
task_uid: "01m9q2c0369kaqd26swmepze37"
task: "T2495"
rev: 3
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1894

Findings of the review of T1894 that don't block the merge (below merge.block_severity):

- F2 low crates/fe-display/src/layout/breakpoint_lane_tests.rs:16: The new lay_out fixture duplicates the buffer, display, selection, FrameInput and measurement setup in layout/annotation_column_tests.rs:20 (lay_out_selected). This creates another independently maintained gutter fixture contrary to the repository's reuse requirement.
  fix: Factor the common setup into layout test support, parameterize the gutter and annotation configuration, and reuse it from both test modules.
  instances: crates/fe-display/src/layout/breakpoint_lane_tests.rs:16


## Scope note (lead, 12-13)

Test-only. The layout tests' shared support is `layout/tests.rs` (its `pub(super)` helpers: Mono, parse, rect, ...). Put one parameterized fixture there (gutter and annotation configuration as arguments) and call it from `annotation_column_tests.rs` (`lay_out_selected`) and `breakpoint_lane_tests.rs` (`lay_out`). No production change, and no fe-gpui or fe-workbench change.

## Implementation notes

- F2: the shared fixture is `lay_out_columns` in `crates/fe-display/src/layout/tests.rs`;
  `annotation_column_tests.rs` (`lay_out_selected`) and `breakpoint_lane_tests.rs`
  (`lay_out`) call it. It reuses that module's `Mono`, `CELL` and `LINE`, and each
  caller goes through the same layout entry point as before.
