---
task_uid: "01m8x4bk4g2y7n4d0qp63v12tc"
task: "T803"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-remote-client --test port_forward passes"
    required: true
    manual: false
  - id: "C2"
    text: "30 consecutive runs of the port_forward binary's still_opening tests pass while another full port_forward run loads the machine"
    required: true
    manual: false
  - id: "C3"
    text: "a_connection_still_opening_goes_with waits for at least one opening connection, with a comment saying why"
    required: true
    manual: false
---

# Flaky test: fe-remote-client port_forward stopping_a_forward_drops_a_connection_still_opening expects exactly one opening connection; a stray loopback connect makes two (Mac T2356)

Flaky test: `fe-remote-client::port_forward stopping_a_forward_drops_a_connection_still_opening` (crates/fe-remote-client/tests/port_forward.rs) failed in T1715's finish gate, run 01m8wehhpkcghkcqd2zjjrjvzr, on the Mac at load 58-91. After 30.17 s it panicked at port_forward.rs:138:9 with `never: the connection is opening`. It passes alone, and it passed in the previous gate (01m8wcjadcdt7ph6k97yzvnhj3, 0.34 s). The file isn't in T1715's diff.

Cause (test-only): the shared helper `a_connection_still_opening_goes_with` waits for `forwards.opening(9) == 1`, exactly 1. By then the withholding host has already received an `Open` (`held.recv()` returned). An `Opening` is pushed before its `Open` is sent and is only removed when the reply ends (forward.rs `Accepting::take`/`open`), and `withholding()` never answers any `Open`. So the count can't be 0. It sat at 2 or more for the full 30 s `WAIT_LIMIT`, which means the forward's 127.0.0.1 listener accepted a second connection that wasn't the test's. Under nextest, other test processes connect to loopback ports at the same time: forward.rs `held()` probes `127.0.0.1` ports upward from a busy one (`a_port_in_use_here_moves_to_the_next_free_one_and_says_so`), and other tests call `refused()` on ports that have just been freed. A stray connection is accepted and opens like any other, and the forward behaves correctly. The test's exact count is the wrong assumption. All three still-opening tests share the helper (`a_disconnect_drops_…`, `closing_the_window_drops_…`), so all three are exposed.

Fix (test-only, port_forward.rs): in `a_connection_still_opening_goes_with`, wait for `opening(9) >= 1`, with a short comment saying why: a stray loopback connection from elsewhere is accepted and held opening too. The rest still holds with a stray: the teardown drops every opening connection (the stop closure's `opening(9) == 0` already checks all of them), and the `Open` answered on `FIRST_DYNAMIC` is cancelled by the client whichever connection it was for. Leave `answered()` alone unless the same failure is seen there.

No regression test (test-only fix). Prove it with repeated runs of the port_forward binary under load.

## Implementation notes

- `a_connection_still_opening_goes_with` now waits for `opening(9) >= 1`; reused the helper and `eventually` as they were.
- `answered()` left alone, as the spec says.
- C2: 30 consecutive `still_opening` runs of the built test binary passed (3 tests each) while a loop ran the full binary alongside (5 full runs, all passed; host load average about 23 on 24 cores just before).
