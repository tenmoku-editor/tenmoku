---
task_uid: "01m8tttmk6anv2s4vkvvvem0rc"
task: "T793"
rev: 3
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "notebook_tests::run_below_queues_cells_in_order_and_shows_states and notebook_tests::revoking_trust_stops_the_kernel each pass 20 consecutive runs (repeated cargo nextest runs of the one test) while the machine is loaded alongside the integration suite, with the evidence in the decision file"
    required: true
    manual: false
  - id: "C2"
    text: "The fix changes only test code, or the task is retyped to a bugfix with a regression test"
    required: true
    manual: false
---

# Fix the flaky notebook_tests run_below_queues_cells_in_order_and_shows_states and revoking_trust_stops_the_kernel: real-kernel cells hold a polled state with a short sleep that load skips past

fe-workbench.notebook_tests::run_below_queues_cells_in_order_and_shows_states failed in a gate and passed only on its reruns.

- Gate run: 01m8tt2ts9r203ves9mwdhsstk
- Candidate: 01m8tr4ztfys876ve2rr5axy0a
- Task: T786
- Rerun results:
  - rerun 1: passed
  - rerun 2: passed
  - rerun 3: passed

Fix the test, not the code under it. Prove the fix with repeated runs under load: `go test -count=20` on the test alongside the integration suite. Record the evidence in the task's decision file (docs/decisions/<task_key>-<slug>.md).
