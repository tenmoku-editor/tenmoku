---
task_uid: "01ma5jhh50hkpwnsmsg9kd2ana"
task: "T560"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "fe-workbench tests remote_port_toast pass 20 runs in a row under load, listed in Implementation notes"
    required: true
    manual: false
---

# Flake: fe-workbench remote_port_toast a_connection_forwards_remote_ports_and_offers_the_sessions_listeners fails under load when free_port's port is taken before the forward binds it (Mac T2584)

## Problem

`fe-workbench tests::remote_port_toast::wiring::a_connection_forwards_remote_ports_and_offers_the_sessions_listeners`
failed in T2571's finish gate (run 01ma56vf7r1hyq5t26gvm7kd92, load 16.7, log
~/.local/state/regatta/runs/01ma56vf7r1hyq5t26gvm7kd92/test.fastedit.log, around line 6895), at
`crates/fe-workbench/src/tests/remote_port_toast.rs:539`. It expected forwards
`[(54179,54181),(54180,54184)]` and got `(54180,54185)`.

The test picks local ports with `free_port()`, which binds port 0, drops the socket and returns the
number. Between that and the forward's bind, another test in the same run took 54184, so the forward
moved to the next free port. This is a time-of-check race in the test. The forwarding code is right.

## Fix

Make the test immune to a port taken between pick and bind, without changing production code. For
example, retry the setup with fresh ports when the declared local port was taken. Or compare the
forwards' remote ports exactly and check each local port echoes, rather than pinning the local
number. Check the file's other tests that use `free_port()` the same way and fix them alike.

This is a test-only fix, so it has no regression test. Prove it with the remote_port_toast tests
passing 20 times in a row under load (e.g. while a workspace build runs), listed in Implementation
notes.

## Implementation notes

- The test now pins only the host ports and reads each forward's actual local port (`local_of`) before each echo check, so a local port taken between `free_port()` and the bind no longer fails it. It was the only `free_port()` user of this kind in the file. Nothing reused or extended elsewhere.
- C1: `remote_port_toast` (21 tests) run 20 times in a row with 8 busy-loop processes as load: 20/20 `ok. 21 passed; 0 failed`.
