---
task_uid: "01m9rgjv73pdawdgsbx5c20jac"
task: "T2501"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T2063

Findings of the review of T2063 that don't block the merge (below merge.block_severity):

- F6 low crates/fe-terminal-view/tests/remote_open.rs:60: The new test helper polls terminal progress using thread::sleep, contrary to the spec's explicit prohibition on sleeps for timing.
  fix: Synchronize through terminal/view events or an explicitly controlled test host, retaining a bounded failure deadline without polling sleeps.
  instances: crates/fe-terminal-view/tests/remote_open.rs:60

## Implementation notes

- F6: `remote_open.rs` drops its polling `until` helper and waits with GPUI's
  `TestAppContext::condition`: the view's notifications wake it, and its 3 s
  timer is the failure deadline.
- Follow-up candidate, outside this scope: the other
  `crates/fe-terminal-view/tests/*.rs` files still have their own sleeping
  `until`-style helpers (`view.rs:40`, `queued_input.rs:42`, `mouse.rs:148`,
  `keyboard.rs:62`, `read_only.rs:56`, and others).
