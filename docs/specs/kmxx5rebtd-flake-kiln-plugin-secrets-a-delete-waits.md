---
task_uid: "01ma7fwdm9r8w02rkmxx5rebtd"
task: "T2622"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Every wait in a_delete_waits_for_a_set_in_flight is bounded: entered (tests/secrets.rs:351) and Gated::set's release recv (:325) use recv_timeout of a few seconds; when entered times out or disconnects the test joins the set thread and panics with its result, so a set that fails before the store fails the test instead of hanging"
    required: true
    manual: false
  - id: "C2"
    text: "The test still asserts set-start, set-end, delete for both delete and delete_all, and passes 50 consecutive runs under load, with the counts in Implementation notes"
    required: true
    manual: false
  - id: "C3"
    text: "Only kiln/crates/kiln-plugin/tests/secrets.rs changes"
    required: true
    manual: false
---

# Flake: kiln-plugin secrets a_delete_waits_for_a_set_in_flight hangs forever under load when set fails before the gated store (entered.recv at tests/secrets.rs:351 never times out)

## Problem
In main's post-merge check (run 01ma12mxpvpe780p502dz04wfh, stage test_all, 12-17 ~04:02Z, .worktrees/.verify/post-b3530a8c5a81364f-1), the kiln-plugin `secrets` binary hung in `a_delete_waits_for_a_set_in_flight`. It was reparented to launchd and held a pipeline slot for 2.5 days at 0% CPU until the lead killed it (12-19), so every gate ran on one slot. The test passes alone.

Cause: main blocks on `entered.recv()` (tests/secrets.rs:351) with no timeout. The Sender lives in the Gated store, which main still holds, so if `PluginSecrets::set` returns Err before calling `Gated::set` (lock, create_dir_durably, read_index, write_index or fsync: src/secrets.rs:124-132, e.g. ENOSPC or EIO under load), nothing sends and the test never ends. The Err only surfaces at `set.join()`, which is never reached.

## Do
Bound both waits with `recv_timeout` (about 5 s). When `entered` fails, join the set thread and panic with its result, so the real error is in the log. Production code is correct (a failed set returns Err); don't change src/. Prove the fix: temporarily make set fail early (e.g. a read-only index dir) and show the test fails within the timeout instead of hanging, then run it 50 times under load (`stress -c 10` or a parallel nextest of kiln-plugin; kiln is its own workspace, so use --manifest-path kiln/Cargo.toml). Put the numbers in Implementation notes.

## Implementation notes

- `entered` and `Gated::set`'s release use `recv_timeout(WAIT)`, 5 s. When `entered` fails, the
  test drops `release`, waits up to `WAIT` for the set thread to finish, then joins it and panics
  with its result. A set stuck before the store therefore fails too, rather than blocking the join.
- Forced early failure (temporary: index directory made 0500 before `set`): the test failed in
  5.10 s with "couldn't lock the secrets index ... Permission denied", with no hang.
- Under load: 50 consecutive runs of the test binary with 10 busy loops on a 14-CPU machine
  (1-minute load average 32.6 at the end): 50 passed, 0 failed, 24 s.
- `kiln/Cargo.toml` does not exist; kiln crates are tested from the root with `-p kiln-plugin`.
- Reused the existing `Gated` store; no new helpers. Only the test file and these notes change.
