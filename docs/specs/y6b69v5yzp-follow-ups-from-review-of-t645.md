---
task_uid: "01m8h88ey9ygphy9y6b69v5yzp"
task: "T768"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T645

Findings of the review of T645 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-acp/src/client.rs:599: The grace period blocks the caller's executor thread for up to 500 ms. A live agent returning either channel-shaped control error deterministically triggers this stall, preventing unrelated futures, timers and cancellation from progressing on that thread. If teardown needs the same executor, the wait also prevents the progress it is trying to observe.
  fix: Use a yielding asynchronous timer for bounded termination detection and propagate that through the asynchronous normalization paths; ensure synchronous start methods do not perform this blocking wait. Add a shared-executor test showing unrelated work progresses during the grace period.
  instances: crates/fe-acp/src/client.rs:599

## Implementation notes

- F3: `ends_soon` now waits on `async_io::Timer` (already fe-acp's, in
  `launch.rs`), and `normalized` is `async`, awaited by `request`, `cancel`
  and the future `start` returns. The grace period and the 1 ms look are
  unchanged.
- The synchronous start methods use `normalized_now`, which never waits.
  Nothing is lost by it: `on_receiving_result` fails only when the callback
  task can't be registered, on a closed task queue, so `ending` is already
  true. Publication errors reach the callback, and so the awaited path.
- Test: `unrelated_work_progresses_during_the_grace_period` in
  `tests/outgoing_disconnect.rs` runs the connection, agent, caller and other
  work on one thread. The other work ends the connection during the grace
  period, so the old blocking wait returns the agent's error unchanged. It
  reuses that file's fake agent, extended with a `session/load` refusal.
- Follow-up: the "look, check a deadline, sleep on a timer" loop is now in
  three places and could be one helper: `crates/fe-acp/src/client.rs:606`
  (`ends_soon`), `crates/fe-acp/src/launch.rs:301` (`AgentProcess::exited`)
  and `crates/fe-acp/src/launch.rs:316` (`AgentProcess::stderr_finished`).
  `launch.rs` is outside this task's scope.
