---
task_uid: "01m9b0jxf8wnwmqmv5kfgvda5n"
task: "T2394"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "a_running_terminal_lane_is_reviewed_decided_and_written_again no longer waits on FSEvents delivery latency with a 20 s wall-clock deadline"
    required: true
    manual: false
  - id: "C2"
    text: "it passes 20 of 20 runs under load (beside the other fe-workbench fsevents-group tests), and the worker records the runs in Implementation notes"
    required: true
    manual: false
---

# Flaky test: fe-workbench lane_worktree::lane_terminal_tests::a_running_terminal_lane_is_reviewed_decided_and_written_again times out under gate load even in the fsevents group (T2391 follow-up)

`fe-workbench lane_worktree::lane_terminal_tests::a_running_terminal_lane_is_reviewed_decided_and_written_again`
still times out under gate load after T2391 put it in the `fsevents` test group:

- T2300's finish gate, 3 times on 12-08 (it blocked on it);
- stack 303's macOS gate on 12-08 (13:40Z and ~14:00Z), all 3 tries, at 21 s with
  "timed out waiting for the lane working again" (crates/fe-workbench/src/lane_terminal_tests.rs:427,
  the 20 s `until` in `until()` at :415).

It passes alone in 1.6-3.2 s (3/3 in the stack-303 worktree). fseventsd had been up 13 days at 7-10 GB RSS
then, so FSEvents delivery is slow under load; the test's 20 s wall-clock deadline then loses the race.

## The fix

Make the wait for "the lane working again" not depend on FSEvents delivery latency. Read how the test
reaches that state (the watcher event that marks the lane dirty after the write), then either:
- after the write, nudge the same code path the watcher would (a rescan or the test hook the lane worktree
  already exposes, if one exists) instead of waiting for a real event; or
- if a real event is the point of the test, keep it but poll the observable state with a deadline of
  at least 60 s, and say in a comment why.

Prefer the first. Don't change production code unless a test hook is missing; if one is, add it under
`#[cfg(test)]`.

Prove it with 20 runs of the test under load (e.g. beside `cargo nextest run -p fe-workbench` of the
other fsevents-group tests), not alone.

## Implementation notes

The test now calls `Workbench::check_lane_tree` (the watcher's debounced check) each round of its `until` instead of waiting for an FSEvents event. No production change, no new hook.

C2: 20/20 passes of the test run one after another while the full `cargo nextest run -p fe-workbench` ran beside them (11-08 session, 2026-12-08).
