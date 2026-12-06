---
task_uid: "01m954pqx0d1zq376sb5y015kp"
task: "T831"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test still proves that running the failing cell again, or deleting its marker, while it runs still stops its batch"
    required: true
    manual: false
  - id: "C2"
    text: "It waits on no transient state shorter than the test controls, and passes 30 of 30 runs while another cargo nextest run loads the machine"
    required: true
    manual: false
---

# Flaky test: fe-workbench notebook_tests run_below_queues_cells_in_order_and_shows_states polls for a 300 ms Running… state and misses it under load (Mac T2377)

Stack 294's macOS gate (12-06, rerun, ~10 min nextest under load) failed once on
`fe-workbench notebook_tests::run_below_queues_cells_in_order_and_shows_states`:
`timed out waiting for the failing cell running` (notebook_tests.rs:538, via `until` at :107, 33.8 s).
The stack doesn't touch notebook_tests.rs; the test passes alone 3 of 3 (about 4 s).

## Cause

The failing cell (notebook_tests.rs:573) is `time.sleep(0.3)` then `raise`. The test polls
(`until`, a draw every 10 ms) for that cell's transient `Running…` state at :538 and again at :552.
Under load one draw plus the kernel's scheduling can outlast the 300 ms window, so the cell goes
straight from queued to `Failed` as far as the test sees, and `until` waits 30 s for a state that has
passed.

## The fix

Test-only. Make the failing cell hold its running state until the test lets it go (e.g. it waits for
a file the test writes after it has seen `Running…`, with a long upper bound), or a much longer sleep,
so the test never races a transient state. Keep what both steps prove: running the failing cell again
while it runs, and deleting its marker while it runs, still stop its batch. No regression test (a
test-only fix can't fail at base on demand); prove it with repeated runs under load (e.g. 30 runs
while another cargo nextest run loads the machine).

## Implementation notes

- The failing cell now loops while `hold.txt` exists (60 s upper bound); the test writes it before each running step and removes it after seeing `Running…`, so no transient state is awaited. Cell kept to the same row count.
- T793 F1: `release` is now written after each trust revocation (root, and `real` for the linked scenario) before the wait.
- Load evidence: `cargo nextest run -p fe-workbench -E 'test(/run_below_queues/)' --retries 0 --stress-count 30` while a second `cargo nextest run -p fe-workbench` (all other tests) ran concurrently: `30/30 stress run iterations: 30 passed` (66.4 s).
