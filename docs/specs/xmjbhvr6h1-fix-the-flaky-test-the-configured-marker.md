---
task_uid: "01m8wr86bd036g0rxmjbhvr6h1"
task: "T802"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "the_configured_marker_follows_configuration_done_not_an_early_stop passes 20 consecutive runs under load alongside the rest of the fe-dap suite, with the evidence recorded in the task's decision file"
    required: true
    manual: false
  - id: "C2"
    text: "The fix changes only test code, or the task is retyped to a bugfix with a regression test"
    required: true
    manual: false
---

# Fix the flaky test `the_configured_marker_follows_configuration_done_not_an_early_stop`, which passed only on reruns

fe-dap::configuration_complete.the_configured_marker_follows_configuration_done_not_an_early_stop failed in a gate and passed only on its reruns.

- Gate run: 01m8wqr6et91b7dp5jdj1z48ww
- Candidate: 01m8wpxe5sjycbngjyaz0sksqh
- Task: T664, which adds this test in crates/fe-dap/tests/configuration_complete.rs. This card waits for T664 to land.
- Rerun results: rerun 1, 2 and 3 all passed.

Fix the test, not the code under it. Prove the fix with repeated runs under load:
`cargo nextest run -p fe-dap --test configuration_complete --retries 0` 20 times while the rest of the fe-dap
suite runs alongside. Record the evidence in the task's decision file (docs/decisions/<task_key>-<slug>.md). If
the cause is a real race in fe-dap rather than in the test, block and say so: the card is then retyped to a
bugfix with a regression test.
