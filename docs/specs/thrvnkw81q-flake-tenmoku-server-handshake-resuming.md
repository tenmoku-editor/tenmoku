---
task_uid: "01m9drbygtc3wjgathrvnkw81q"
task: "T2464"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "Implementation notes name the step that hangs and its cause, with the evidence (a sample or a loop run)"
    required: true
    manual: false
  - id: "C2"
    text: "A dropped client's hang-up reliably reaches the daemon: the fix is in crates/tenmoku-server/src/daemon.rs and changes no wire protocol"
    required: true
    manual: false
  - id: "C3"
    text: "Regression test a_dropped_clients_hangup_reaches_the_daemon (crates/tenmoku-server/tests/hangup.rs) fails at base on demand and passes with the fix; its at-base failure rate is in Implementation notes"
    required: true
    manual: false
  - id: "C4"
    text: "Every wait in resuming_a_session_in_its_grace_attaches_to_it and in the regression test is bounded under 60 s with an assert message"
    required: true
    manual: false
  - id: "C5"
    text: "The handshake and hangup tests pass 200 consecutive runs under load with no hang, the count recorded in Implementation notes"
    required: true
    manual: false
---

# Flake: tenmoku-server::handshake resuming_a_session_in_its_grace_attaches_to_it hangs to nextest's 60 s timeout under load (post-merge ed315e266)

Main's post-merge check for T2430 (ed315e266, run 01m9dd56hza3153sba7ghs4t2f) hung in `tenmoku-server::handshake resuming_a_session_in_its_grace_attaches_to_it` (crates/tenmoku-server/tests/handshake.rs:94) until nextest's 60 s timeout.

Round 1 found the cause (see the block note): the daemon never sees the dropped client's EOF. `socket_link`'s Writer::drop (crates/tenmoku-server/src/daemon.rs:267) does `shutdown(Shutdown::Write)`; on macOS, while the client's own reader thread is parked in recvfrom on the same socket, that hang-up can go unseen by the server's blocked read (about 1 in 100 runs of the test binary under load). `shutdown(Both)` gave 0 hangs in 600 runs under the same load.

Do:
- Fix it in daemon.rs: make a dropped client's hang-up reliably reach the daemon, e.g. `shutdown(Shutdown::Both)` when the link's last half is dropped, or another way the daemon detects the lost peer. Keep the change small and don't change the wire protocol.
- Regression test, `a_dropped_clients_hangup_reaches_the_daemon` in the new file crates/tenmoku-server/tests/hangup.rs (its own test binary, like the others), using only the base API so it compiles at base: drive the hang-up path (open a session, drop the client while its reader is blocked, wait for detach) enough times in one test, each wait bounded well under 60 s with an assert message, that it fails at base on demand. Record the at-base failure rate in Implementation notes. If no test can fail at base on demand, block with the evidence instead of shipping a test that can't.
- In handshake.rs, bound the waits under nextest's 60 s (WAIT_LIMIT below 60 s, or assert on wait_for with a message) so a miss reports instead of hanging.

## Implementation notes

- **Hang (C1):** `resuming_a_session_in_its_grace_attaches_to_it` waits in `Daemon::wait_for` (server.rs, WAIT_LIMIT 60 s = nextest's timeout) for the dropped client's session to show detached. `sample` of a hung process: daemon-session thread in `Mux::accept` (link never lost), its mux-reader in `recvfrom`, the client's writer thread gone, the client's reader in `recvfrom`. An eprintln in `socket_link`'s `Writer::drop` showed the client's `shutdown(Write)` ran and returned Ok, yet the daemon's read got no EOF. Loop under 14 busy loops: about 1 hang in 100 runs; keeping the 30 s hello read timeout ended the hang at exactly 30 s, so it is not the timeout clear.
- **Fix (C2):** `socket_link`'s `Writer::drop` shuts `Shutdown::Both` (daemon.rs). No wire change.
- **Regression test (C3):** `tests/hangup.rs` runs 8 clients x 40 sessions at once, each dropped with its reader parked, each detach wait bounded to 20 s. At base it failed 6 of 10 runs with no load; with the fix it passes.
- **Bounded waits (C4):** new `common::wait_within` (polling, caller's limit, assert message) used in handshake.rs and hangup.rs.
- **Soak (C5):** 200 loops of (hangup + handshake binaries) under 14 busy loops, 0 failures or hangs.
- Reuse: extended `Daemon::snapshot` polling via a helper in `tests/common` rather than a second wait API.
