---
task_uid: "01m969d6s17e5fjs9jy8g6czzv"
task: "T837"
rev: 1
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "F9: a late completion delivery (take_ended resuming after detach and take_views already removed the entry) never recreates the removed entry, while entries genuinely awaiting start metadata are still kept"
    required: true
    manual: false
  - id: "C2"
    text: "a deterministic regression test in plugin_jobs_tests.rs pauses completion delivery after the queue result is taken, detaches and polls, resumes delivery, and asserts the board drains and polling goes idle; the fe-workbench plugin_jobs tests pass and clippy --all-targets is clean"
    required: true
    manual: false
---

# Follow-ups from review of Mac T1704 (Mac T2374)

Findings of the review of T1704 that don't block the merge (below merge.block_severity):

- F9 medium crates/fe-workbench/src/plugin_jobs.rs:376: The new retention rule can permanently retain a completed job. After a noted worker ends, take_ended can remove its result from the queue and pause before locking the board; detach then marks the entry terminal, and take_views emits and removes it. Resuming take_ended recreates an entry with shown=None. Its metadata was already delivered and will never arrive again, so the new rule retains it forever, leaking entries and preventing subsequent polling from becoming idle after unloading.
  fix: Prevent late completion delivery from recreating an already-removed entry, while preserving entries genuinely awaiting start metadata. Add a deterministic regression test that pauses completion delivery after extracting the queue result, detaches and polls, then resumes delivery and verifies that the board drains.
  instances: crates/fe-workbench/src/plugin_jobs.rs:376, crates/fe-workbench/src/plugin_jobs.rs:523
