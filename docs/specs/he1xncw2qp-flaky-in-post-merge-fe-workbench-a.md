---
task_uid: "01m98zbq4dt29arnhe1xncw2qp"
task: "T859"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: ".config/nextest.toml puts both tests in the fsevents test group, and the group's comment names them"
    required: true
    manual: false
  - id: "C2"
    text: "tenmoku-server watch_service a_watch_of_this_host_reports_a_file_made_once_it_is_on fails with a message within about 30 s when no batch names the made file, and still passes when one does"
    required: true
    manual: false
---

# Flaky in post_merge: fe-workbench a_running_terminal_lane_is_reviewed_decided_and_written_again and tenmoku-server watch_service a_watch_of_this_host_reports_a_file_made_once_it_is_on starve beside the FSEvents floods: put them in the fsevents test group and bound the tenmoku-server wait (Mac T2391)

Main's post_merge check (test_all) failed twice on 12-07 on the same two tests, both of which wait on real
file-watch events (runs 01m98vn8ekv1bmggv1aqkw3hsf and 01m98xd4ksn1mkaqd736e510x7, logs under
~/.local/state/regatta/runs/<run>/test_all.fastedit-all.log). This froze the repo after T2384.

1. `fe-workbench lane_worktree::lane_terminal_tests::a_running_terminal_lane_is_reviewed_decided_and_written_again`
   fails at 21 s with "timed out waiting for the lane working again"
   (crates/fe-workbench/src/lane_terminal_tests.rs:427, the 20 s `until` at :479).
2. `tenmoku-server::watch_service a_watch_of_this_host_reports_a_file_made_once_it_is_on` hangs to
   nextest's 600 s timeout (crates/tenmoku-server/tests/watch_service.rs:213). Its loop over `batch()`
   has no deadline, and `stream.recv()` blocks.

Both pass alone (the tenmoku-server test takes 0.13 s). These are the same class as T2389 (63a2f080):
FSEvents delivery is starved while the 100k-file FSEvents floods run beside them.

## The fix

- `.config/nextest.toml`: add both tests to the `fsevents` test group override, exactly as T2389 did
  (`package(fe-workbench) and test(=lane_worktree::lane_terminal_tests::a_running_terminal_lane_is_reviewed_decided_and_written_again)`;
  `package(tenmoku-server) and binary(=watch_service) and test(=a_watch_of_this_host_reports_a_file_made_once_it_is_on)`).
  Extend the group's comment to name them.
- In tenmoku-server's watch_service.rs, give the wait for the made file a deadline (e.g. 30 s, using a
  recv with a timeout if `Stream` has one, or bounding the loop), so a lost event fails fast with a
  message instead of hanging 600 s. Don't weaken what the test proves.

Prove it with both tests passing in a full `cargo nextest run --workspace` under load, or 20 of 20 runs
beside a run of the fsevents-group tests.

## Implementation notes

- Both tests are in the `fsevents` group (checked with `cargo nextest show-config test-groups`).
- `Stream` has no timed `recv`, so the made-file loop runs on a thread and the test waits for it
  with `recv_timeout(30 s)`. A temporary never-matching condition failed at 30.02 s with
  "no batch named ... in 30s".
- 20 of 20 runs of both tests passed beside 8 repeated runs of the other group tests (load about 44,
  Linux).
- `crates/tenmoku-server/tests/pty_service.rs:110` has a per-event deadline `next(&mut Stream)`.
  It's outside this task's scope and not copied; a follow-up could move it to `tests/common` and
  bound the other `recv` calls in watch_service.rs with it.
