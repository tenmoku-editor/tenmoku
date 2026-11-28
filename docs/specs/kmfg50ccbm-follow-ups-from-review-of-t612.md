---
task_uid: "01m8esfxdp6brdh7kmfg50ccbm"
task: "T762"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T612

Findings of the review of T612 that don't block the merge (below merge.block_severity):

- F4 medium crates/fe-runlog/src/history.rs:202: Sequence exhaustion remains possible: a file with seq=18446744073709551614 loads successfully. The first nonempty record saves u64::MAX, which the loader now rejects, losing history on reload; a second record on the same History panics with overflow checks or wraps and breaks eviction ordering.
  fix: Handle exhaustion before incrementing, preferably by rebasing sequence values while preserving eviction order. Add coverage that loads u64::MAX-1, records multiple runs, and reloads without losing history.
  instances: crates/fe-runlog/src/history.rs:202, crates/fe-runlog/src/history.rs:99

## Implementation notes

- F4: `History::record` renumbers the kept runs from 1 before the sequence
  would reach `u64::MAX` (the value the loader rejects). Order and ties between
  tests of one run are kept, so eviction and `find` behave as before.
- The test reuses the `dir`, `only_file` and `t` helpers of
  `crates/fe-runlog/tests/history.rs`.
