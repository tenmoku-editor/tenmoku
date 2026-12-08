---
task_uid: "01m99kcwh7ztw7672mgb2jr6bv"
task: "T866"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Both tests are in the profile.ci retries = 2 override in .config/nextest.toml, and the block's comment counts and explains them"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest show-config test-groups --profile ci (or nextest list --profile ci) still parses the config"
    required: true
    manual: false
---

# Retry the two FSEvents watch tests T2391 grouped (fe-workbench a_running_terminal_lane_is_reviewed_decided_and_written_again, tenmoku-server a_watch_of_this_host_reports_a_file_made_once_it_is_on) in nextest's profile.ci retries override (Mac T2392)

## Why
T2391 put fe-workbench `lane_worktree::lane_terminal_tests::a_running_terminal_lane_is_reviewed_decided_and_written_again` and tenmoku-server `watch_service` `a_watch_of_this_host_reports_a_file_made_once_it_is_on` in the nextest `fsevents` group. Both still failed in two full Mac gate runs of stack 301 (12-07, logs ~/.local/share/fastedit-lead/stack-301.log and stack-301.r2.log), and both pass alone in ~1 s.

Triage (12-07): neither test has a race. Test 1 writes its file only after `LocalWatch::watch` returns, and notify 8.2 returns only once `FSEventStreamStart` has run. Test 2's watcher is long-lived. A notify probe under file churn lost 26 of 30 events on fresh streams and about the same share on a long-lived one, with no drop or rescan flag; light churn delayed delivery up to 21.6 s. The fsevents group keeps its ~10 tests apart from each other, not from the other ~13.8k tests churning tempdirs beside them. This is the same FSEvents loss the six tests already in the `profile.ci` `retries = 2` override have.

## Change
In `.config/nextest.toml`, add both tests to the existing `[[profile.ci.overrides]]` block with `retries = 2` that lists the six real-FSEvents tests, and update its comment ("These six tests" → eight, naming why). Keep them in the fsevents group too. Test-only config; no code change.
