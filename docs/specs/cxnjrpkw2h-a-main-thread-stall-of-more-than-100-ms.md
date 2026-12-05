---
task_uid: "01m929js79sh3824cxnjrpkw2h"
task: "T518"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "In an interactive call, a buffer or navigation import (plugin_bridge.rs Buffers::on_main) waits for the main thread until the call's own deadline plus what is left of its program share, and charges the time it waited to ProgramBudget (now pub remaining/charge): tests::plugin_main_thread_wait::a_stalled_main_thread_leaves_the_call_its_time passes and fails at base"
    required: true
    manual: false
  - id: "C2"
    text: "A stall past the share still fails the import, and the job never runs: tests::plugin_main_thread_wait::a_stall_past_the_share_still_fails_the_read"
    required: true
    manual: false
  - id: "C3"
    text: "commands.invoke in an interactive call waits within the share and moves the call's deadline back by the time charged, as spawn does, covered by a new test in kiln-plugin commands.rs mod tests; a background job's waits still count against its wall time (buffers_unless and on_main_cancelled_by unchanged)"
    required: true
    manual: false
  - id: "C4"
    text: "A plugin's own time still times out: an_infinite_loop_is_interrupted, a_call_that_returns_past_its_deadline_times_out and plugin_bridge_tests' Handoff tests pass unchanged"
    required: true
    manual: false
  - id: "C5"
    text: "limits.rs CALL_DEADLINE/PROGRAM_DEADLINE docs, the plugin_bridge.rs module doc and the Handoff doc state the new policy; cargo clippy -p fe-workbench -p kiln-plugin --all-targets -- -D warnings is clean"
    required: true
    manual: false
---

# A main-thread stall of more than 100 ms while a plugin waits in buffer.read, navigation.open or commands.invoke unloads the plugin with Timeout: charge main-thread waits to the call's program share, as net.fetch is, so CALL_DEADLINE counts only the plugin's own time

A plugin is unloaded with `Stopped(Timeout)` ("a call ran past its 100ms deadline") when the app's main thread stalls for more than 100 ms while the plugin waits in an import that hands work to it: the buffer imports (`buffer.read`/snapshot, edit, propose), `navigation.open` and `trusted_roots`, and `commands.invoke`. The stall isn't the plugin's own time. Decision (user, 2026-12-05): `CALL_DEADLINE` measures the plugin's own time only. Waiting on the main thread doesn't count against it, the same as a program run or a `net.fetch`.

## Where it happens today

- The app runs plugins in `crates/fe-workbench/src/plugin_host.rs`'s own `Guest::guarded`/`start`, which mirror kiln-plugin's `runner.rs`. The epoch callback and `passed()` test `Instant::now() >= program_runs.extend(deadline)`, and a call that returns late has overrun too. Only `ProgramBudget::spent()` moves that deadline back.
- `crates/fe-workbench/src/plugin_bridge.rs`: `Buffers::on_main` (it serves `Buffers` and `Editors`) hands a job to the main thread through a `Handoff` whose deadline is `CallDeadline::get()`, the call's deadline moved back only by program runs. The plugin thread blocks there. When the main thread is late, the handoff is abandoned and the wall time already counts. The call then returns past its deadline and is unloaded.
- `kiln/crates/kiln-plugin/src/commands.rs`: `Host::invoke` waits on the app's dispatcher (the bridge's main thread in the app) until `self.deadline`.

## Fix: charge main-thread waits to the call's program share (precedent: net.fetch, commit 41e6b56df)

`process.spawn` (process.rs) and `net.fetch` (net.rs) already do this. Do the same for main-thread waits:
1. kiln-plugin `process.rs`: make `ProgramBudget::remaining` and `ProgramBudget::charge` `pub` and fix their docs. They are `pub(crate)` today, so fe-workbench can't call them.
2. `plugin_bridge.rs`, `Buffers::on_main`, interactive calls only (`cancelled: None`): when `program_runs.remaining()` is `Some(share)`, the handoff's deadline is `CallDeadline::get()` (the call's own time left) plus `share`. After the wait, whether it succeeded or failed, `program_runs.charge(started.elapsed())`. `charge` is capped at what is left of the share. `CallDeadline::get()`, the runner's epoch callback and `passed()` all read `program_runs.extend(..)`, so they move together. Nothing in `plugin_host.rs` needs to change. With nothing armed (no call running), the `fallback` stays as it is.
3. Background jobs keep today's behaviour: `buffers_unless` / `on_main_cancelled_by` and their wall time. A job's waits still count against its wall.
4. kiln-plugin `commands.rs` `Host::invoke`: as `net.fetch` does. In an interactive call (no job control), wait until `self.deadline` plus `program_runs.remaining()`, then charge the elapsed time and move `self.deadline` back by what was charged, as `spawn` does.
5. Update the docs to the new policy: limits.rs `CALL_DEADLINE` and `PROGRAM_DEADLINE` ("a call holds its thread at most CALL_DEADLINE + PROGRAM_DEADLINE" stays true), the plugin_bridge.rs module doc ("Buffers" bullet) and the `Handoff` doc.

A stall longer than the 10 s share still ends the wait and fails the import, and from then on it counts. A plugin that spins in its own wasm still times out at 100 ms.

## Tests

Regression test, in a new file `crates/fe-workbench/src/tests/plugin_main_thread_wait.rs`, declared with one `mod plugin_main_thread_wait;` line in `crates/fe-workbench/src/tests/mod.rs`. Write it against base APIs only, because both files are carried to base: `Bridge::new`, `serve`, `CallDeadline::new/set`, `bridge.buffers`, `HostState::new`, and `ProgramBudget::arm/extend/spent`. Model it on `plugin_bridge_tests.rs`'s `a_program_run_leaves_the_call_its_time_on_the_buffers`, copying the small window and file setup it needs.
- `a_stalled_main_thread_leaves_the_call_its_time`: arm `program_runs` with `PROGRAM_DEADLINE` and set the call deadline to now + 100 ms. A thread then calls `buffers.snapshot(id)` while the test thread doesn't run the executor for 300 ms, and serves it after that. Assert that the snapshot is `Some("alpha\n")` and that `program_runs.extend(Some(call_deadline))` is later than the moment the read returned (the call hasn't overrun). At base the handoff is abandoned at 100 ms, so the read is `None` and nothing is charged. Before handing it in, check by hand that it fails at base 5 of 5 times.
- `a_stall_past_the_share_still_fails_the_read` (not a regression test): arm a 200 ms share with a 50 ms deadline and stall for 600 ms. The read is `None`, the job never runs, and what was charged is at most the share.
- In kiln-plugin `commands.rs`'s existing `mod tests`: a test that an invoke answered after the deadline, within the share, succeeds and moves `deadline` back.

Leave alone (carried to base or out of scope): `plugin_format_tests::a_formatter_overrunning_its_deadline_stops_the_plugin`. Its main thread never serves, so with the fix the read waits out deadline + share (~12 s) and the call still overruns. The test passes unchanged but about 10 s slower. Don't edit it. The `Handoff` unit tests in `plugin_bridge_tests.rs` keep their API. `plugin_lsp.rs` (`lsp.request`/`notify`): the main-thread hop is quick and the wait is on an external server. That's a separate decision, out of scope.

## Relation to T2360 / T2363

Both are test-only workarounds for this class. Their spec says "Out of scope, flagged for the lead". Once this lands, their cause (a test thread that draws while a plugin waits on a handoff) no longer unloads the plugin. Make T2360 and T2363 depend on this card, then drop them or narrow them to their "20 loaded runs pass" proof.

## Implementation notes

- Reused: `ProgramBudget::remaining`/`charge` (kiln-plugin process.rs, now `pub`) and the `net.fetch` pattern (net.rs `Host::fetch`) for both new waits; `tests::find_bar::opened`/`pane`/`editor` for the regression tests' window and file, so no setup was copied out of `plugin_bridge_tests.rs`; `plugin_bridge::{buffer_id, snapshot}` to name the buffer and read its version; `commands.rs`'s own `Withheld` dispatcher for the invoke test.
- `Buffers::on_main` (plugin_bridge.rs): only an interactive wait with both a call deadline and an armed share waits into the share and charges it. A background job (`cancelled: Some`) and a wait with no call running (the `fallback`) are as before.
- `commands.rs` `Host::invoke`: likewise only with no job control, a deadline and an armed share; otherwise it calls `Attached::invoke` as before.
- A buffer wait can't move `HostState::deadline`: fe-workbench doesn't reach the store's state from the bridge. So the bridge charges with `ProgramBudget::charge_elsewhere`, which holds what it charged. `commands.invoke` first moves `HostState::deadline` back by `take_elsewhere()`, so every charge moves the store's deadline once, as it moves the runner's (`extend`). Review round 1 F1 found the earlier double count. Its regression test is `commands::tests::an_invoke_after_a_wait_charged_elsewhere_has_what_is_left_of_the_share`, which fails without the fold. `spawn` and `net.fetch` don't read the deadline, so they don't need it.
- `a_stall_past_the_share_still_fails_the_read` stalls an edit, not a read, so "the job never runs" can be seen: the buffer text is unchanged once the main thread comes back. The read after it then fails at once, the share spent.
- `a_stalled_main_thread_leaves_the_call_its_time` failed at base 5 of 5 times (the read is `None`).
- `cargo clippy -p fe-workbench -p kiln-plugin --all-targets -- -D warnings` reports one error, `unreachable_pub` on `crates/fe-workbench/src/test_support_window.rs:13`. That file is unchanged here and fails the same way at base. The changed files are clean.
- Blocked on scope: `kiln/crates/kiln-plugin/tests/commands.rs`, `running_a_plugin_command_calls_run_command_under_the_deadline`, fails in the fast gate (`still running after 2 s`). Its last part asserts that an invoke the app never answers ends at the 200 ms call deadline, which C3 changes: the invoke now waits out deadline + share (`PROGRAM_DEADLINE`, 10 s), then the call times out. Proposed change, verified locally (the file's 10 tests pass, 10.5 s): import `limits::{Limits, PROGRAM_DEADLINE}`; run that last invoke without `bounded` (`let started = Instant::now(); let error = invoke.run(&Value::Null).unwrap_err(); let took = started.elapsed();`); keep the "timed out" assertion; assert `took >= deadline + PROGRAM_DEADLINE`; reword the comment to "An invoke the app never answers waits out the deadline and the call's program share, then the call times out, and its request is cancelled." No other test failed in the fast gate (6689 of 6690 passed).
- Unblocked (revision 2, `tests/commands.rs` in scope): applied the change above. It uses only `limits::PROGRAM_DEADLINE`, which is `pub` at base. No other test in the file depends on the invoke deadline.
