---
task_uid: "01m8evsvzpm6jckrcqngga9143"
task: "T763"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T611

Findings of the review of T611 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-workbench/src/run_process.rs:269: Cancellation now acquires the state mutex on the main thread, while the runner holds that mutex across command.spawn(). If startup stalls accessing an executable or cwd on a slow filesystem, cancelling or dropping RunProcess freezes the main thread and cannot mark the Run Cancelled. The previous atomic cancellation avoided this dependency.
  fix: Make foreground cancellation nonblocking and coordinate startup/group publication without requiring foreground hooks to acquire a mutex held across spawn. Add coverage that pauses startup and verifies cancel and drop return promptly.
  instances: crates/fe-workbench/src/run_process.rs:269, crates/fe-workbench/src/run_process.rs:282, crates/fe-workbench/src/run_process.rs:484, crates/fe-workbench/src/run_process.rs:540, crates/fe-workbench/src/run_process.rs:568

- F4 medium crates/fe-workbench/src/run_process.rs:782: Reader-thread creation failures only log a warning and close the affected pipe. The runner continues without that stream and can report Passed despite never delivering its output to the parser. The new thread-failure injection covers only the stopper and runner, leaving both reader failures untested; this behavior predates this round.
  fix: Propagate reader startup failures, stop the process group, and finish the Run as Failed with an output diagnostic. Add fault-injected coverage for each reader.
  instances: crates/fe-workbench/src/run_process.rs:608, crates/fe-workbench/src/run_process.rs:609, crates/fe-workbench/src/run_process.rs:782

## Implementation notes

- F3: `Shared::cancelled` is an `AtomicBool` outside the `State` mutex, so `cancel`, drop and `quit` (try_lock only) never wait for a spawn. The stopper polls it every `POLL`.
- F4: `read_lines` returns the thread-start error; the runner cancels, says why on stderr (reusing the cant-run message) and ends the run Failed. `spawn_thread` (test fault injection) now also starts the readers, and children inherit the remaining thread budget.
- Reused: `spawn_thread`/`THREADS_LEFT`, the existing `start`, `sh`, `wait_until` test helpers.
