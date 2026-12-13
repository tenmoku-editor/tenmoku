---
task_uid: "01m9q32qanfbjwjdmqr2kak51s"
task: "T2496"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "signals_dont_wait_for_the_hosts_answer calls interrupt() and terminate() while the wire is paused, both return true, and after resume the host's kill handle has received Interrupt then Terminate, in that order"
    required: true
    manual: false
  - id: "C2"
    text: "The test no longer asserts the order in which the shell runs its INT and TERM traps; the program exits with code 3 from its TERM trap; no wait for the program between the two signals"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-remote-client --test remote_process signals_dont_wait_for_the_hosts_answer --stress-count 300 --no-fail-fast passes 300/300 with the CPU loaded (one yes \u003e/dev/null per core); Summary lines for base and fix are in Implementation notes"
    required: true
    manual: false
  - id: "C4"
    text: "No production code changes; the rest of fe-remote-client's remote_process tests pass"
    required: true
    manual: false
---

# Flake: fe-remote-client remote_process::signals_dont_wait_for_the_hosts_answer reads "terminated" first: macOS bash runs the TERM trap before the deferred INT trap; check the signal order at the host's kill handle

## Problem

`fe-remote-client::remote_process signals_dont_wait_for_the_hosts_answer`
(crates/fe-remote-client/tests/remote_process.rs:700) fails under gate load
with `left: "terminated" right: "interrupted"` at :717. It failed three finish
gates on 12-12/12-13 (runs 01m9mnhpjhz77yghx7hv3t01zq, 01m9neza2vk9k1hf0pzdtzmp08,
01m9nwftr34ca4h63h27a0rjkv; T2066's and T2476's lanes). On 12-13 it failed
45 of 200 `--stress-count` runs with the CPU loaded.

## Cause

The signals travel in order. The shell is what reorders them.

- Client: `RemoteKill::signal` (crates/fe-remote-client/src/remote/process.rs:468)
  queues `ProcessOp::Signal` on the link with `mux().notify` in the caller's
  thread. Two calls from one thread go out in the order they were made.
- Server: one accept loop (crates/tenmoku-server/src/server.rs:301-305) passes
  each PROCESS op to `process::serve`. That function handles `Signal` inline
  (crates/tenmoku-server/src/process/mod.rs:195-201), with no thread per op.
  So `kill` runs for INT and then for TERM.
- Delivery: `TreeHandle::interrupt` and `terminate` call
  `kill(-pgid, INT|TERM)` on the group
  (kiln/crates/kiln-core/src/platform/process_tree.rs:74-95). The group includes
  the foreground `sleep 0.01`.
- The shell: on macOS, `/bin/sh` is bash 3.2.57. While bash waits for a
  foreground child, it defers the SIGINT trap until it has reaped the child.
  It drops the trap when the child did not die of SIGINT, for example a
  `sleep` that was just exiting or had not yet exec'd. The TERM trap runs
  as soon as the signal arrives, and its `exit 3` ends the shell before the
  INT trap runs. The trap order therefore depends on timing, even though
  delivery is in order.
- Repro without the wire (python `killpg` INT then TERM, the same script):
  250 of 300 runs printed only `terminated`. With a TERM trap that does not
  exit, 164 of 200 runs printed `terminated` before `interrupted`. With a
  0.2 ms gap, 12 of 150 runs still lost the INT trap.
- POSIX does not say in which order a process sees signals that are pending
  together, so asserting the trap order on stdout is a test-only race. No
  production change is needed.

## Fix

Test only, in crates/fe-remote-client/tests/remote_process.rs:

- Check the order at the host's kill handle, not in the shell's traps. Extend
  the file's `Watched` host (:467, built by `watching` at :476) so that a
  spawned program's `ProcessIo.kill` is wrapped in a recording `ProcessKill`.
  The wrapper reports each `interrupt`/`terminate`/`kill` on an mpsc channel
  and then forwards the call to the `LocalProcess` handle. Do not write a
  second host wrapper.
- In the test, keep `wire.pause()` before both `interrupt()` and `terminate()`,
  and keep their `true` results. That is the test's point: neither waits for
  the host's answer. After `wire.resume()`, assert that the recorder gives
  Interrupt and then Terminate, in the order sent.
- Have the script ignore or no-op INT (`trap : INT`) and exit on TERM
  (`trap 'exit 3' TERM`). Assert `exited.wait()` gives code 3. Drop the
  `interrupted`/`terminated` stdout asserts. `interrupt_sends_sigint_to_the_tree`
  (:196) already proves that a remote INT reaches the program.
- Do not wait for an ack from the program between the two signals. That would
  defeat the test.

## Proof

Run the test with `--stress-count 300 --no-fail-fast` while the CPU is loaded
(one `yes >/dev/null` per core). It should pass 300/300; the base failed 45/200
under the same load. Paste the Summary lines from the base and the fix into
`## Implementation notes`.

## Implementation notes

- Reused the file's `Watched` host: it now also wraps `ProcessIo.kill` in a recording `ProcessKill` (`Recorded`) when built by `recording_signals`, which sits beside `watching`. No second host wrapper.
- Stress run: `cargo nextest run -p fe-remote-client --test remote_process signals_dont_wait_for_the_hosts_answer --stress-count 300 --no-fail-fast`, one `yes >/dev/null` per core.
  - Base: `Summary [  50.171s] 300/300 stress run iterations: 255 passed, 45 failed`
  - Fix: `Summary [  48.658s] 300/300 stress run iterations: 300 passed`
- The whole `remote_process` file: `16 tests run: 16 passed`. No production code changed.
