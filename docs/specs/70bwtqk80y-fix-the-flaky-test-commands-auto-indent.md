---
task_uid: "01m96q0t9hffdb0t70bwtqk80y"
task: "T845"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "commands::auto_indent_host_tests::a_slow_seed_still_catches_up_by_a_long_deadline passes 20 consecutive runs under load alongside the integration suite, with the evidence in the decision file"
    required: true
    manual: false
  - id: "C2"
    text: "The fix changes only test code, or the task is retyped to a bugfix with a regression test"
    required: true
    manual: false
---

# Fix the flaky test `commands::auto_indent_host_tests::a_slow_seed_still_catches_up_by_a_long_deadline`, which passed only on reruns

fe-gpui.commands::auto_indent_host_tests::a_slow_seed_still_catches_up_by_a_long_deadline failed in a gate and passed only on its reruns.

- Gate run: 01m96nzfpprdxc1e49cf2xr8p7
- Candidate: 01m96ksresnnhpy9ndww71hbc7
- Task: T838
- Rerun results:
  - rerun 1: passed
  - rerun 2: passed
  - rerun 3: passed

Fix the test, not the code under it. Prove the fix with repeated runs under load: `go test -count=20` on the test alongside the integration suite. Record the evidence in the task's decision file (docs/decisions/<task_key>-<slug>.md).
