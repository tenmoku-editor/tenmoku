---
task_uid: "01m9708vj4g6r0h4hvpf0zff2f"
task: "T846"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "acp_host::tests::process::editing_a_linked_settings_files_target_mid_turn_cancels_the_turn passes 20 consecutive runs under load alongside the integration suite, with the evidence in the decision file"
    required: true
    manual: false
  - id: "C2"
    text: "The fix changes only test code, or the task is retyped to a bugfix with a regression test"
    required: true
    manual: false
---

# Fix the flaky test `acp_host::tests::process::editing_a_linked_settings_files_target_mid_turn_cancels_the_turn`, which passed only on reruns

fe-workbench.acp_host::tests::process::editing_a_linked_settings_files_target_mid_turn_cancels_the_turn failed in a gate and passed only on its reruns.

- Gate run: 01m96zq9xh842meb6s1tmhnwxk
- Candidate: 01m96x2nbgwbgnf1bdepa6845e
- Task: T828
- Rerun results:
  - rerun 1: passed
  - rerun 2: passed
  - rerun 3: passed

Fix the test, not the code under it. Prove the fix with repeated runs under load: `go test -count=20` on the test alongside the integration suite. Record the evidence in the task's decision file (docs/decisions/<task_key>-<slug>.md).
