---
task_uid: "01m9b5dpetm50fb3d8qacsw3gq"
task: "T868"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-project tests/watch_search_host.rs a_watcher_that_never_names_the_file_fails_at_the_deadline_with_what_it_saw (the test that sends other.rs and calls changes_through with a 60 ms deadline; review F3 of T2104 cited stale lines :429/:430) no longer depends on wall-clock scheduling: its batch and rewrite diagnostic assertions (report names other.rs and 'rewrote the file') hold even when the thread is descheduled past the deadline, by a controllable clock or by testing the deadline separately from the batch/rewrite diagnostics, and the deadline failure ('changes missing at the deadline') stays tested"
    required: true
    manual: false
  - id: "C2"
    text: "On Linux under load, the reworked tests pass 20 of 20 repeated runs beside a run of the fe-project test suite (cargo nextest run -p fe-project), with the commands and counts recorded in Implementation notes"
    required: true
    manual: false
---

# Follow-ups from review of T2104 (Mac T2393)

Findings of the review of T2104 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-project/tests/watch_search_host.rs:430: The new diagnostic assertions introduce another load-sensitive failure: this test requires a batch and a rewrite within a 60 ms wall-clock deadline. If descheduled after receiving other.rs until that deadline expires, changes_through correctly returns a deadline failure without rewriting, but this assertion fails. Descheduling before the first receive can also fail the other.rs assertion.
  fix: Use a controllable clock for the diagnostic sequence, or separate deadline testing from batch/rewrite diagnostic testing so those assertions do not depend on completing intermediate steps within 60 ms.
  instances: crates/fe-project/tests/watch_search_host.rs:429, crates/fe-project/tests/watch_search_host.rs:430

## Implementation notes

- `changes_through` now wraps `changes_through_by`, which reads the elapsed
  time from a closure. The other callers are unchanged. The never-named test
  drives it with a `Cell` clock that advances only when a scripted quiet period
  times out, so the batch, the rewrites and the deadline failure don't depend
  on scheduling. It reuses the existing `batch`, `paths` and `Wait::report`
  helpers.
- C2 (Linux, 24 cores, 48 busy loops, load average 64 at the end of the 20 runs):
  - In a loop beside the runs: `cargo nextest run -p fe-project`. 5 suite runs,
    each 310 passed, 3 skipped.
  - 20 times: `cargo nextest run -p fe-project --test watch_search_host -E
    'test(/^a_watcher_that_never|^a_quiet_watcher|^a_disconnected|^a_wait_goes_on/)'`.
    20 of 20 runs passed, 4 tests each.
