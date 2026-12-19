---
task_uid: "01ma5jh9ndhtzykzyx9ff03q61"
task: "T559"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-remote-client test reconnect passes a 500-run nextest stress under load with a 30 s timeout and no hang, listed in Implementation notes"
    required: true
    manual: false
---

# Flake: fe-remote-client reconnect a_stale_token_gets_a_fresh_session hangs ~1% under load: drop_link waits forever when the daemon misses a link cut right after a new session (Mac T2585)

## Problem

`fe-remote-client` test `reconnect::a_stale_token_gets_a_fresh_session` hangs about 1% of the time
under load and times out at 600 s. A passing run takes under 1 s.

- It turned main red on c155d8363 (main-watch run 01ma571xphqz7ga12ef4madpy2). The other 15510 tests
  passed.
- It hung the same way earlier in post-merge runs 01m9ssjs6a55ea9p4b5fg7dbws (f339011e) and
  01m9j9e9kvdbyrq1p1dcp7v86e (dce0abf17).
- Stress run at c155d8363 (`nextest --stress-count`, 30 s timeout, load 15-17): it hung 3 of 300 and
  3 of 200.

The hang is always in the test's `InProcess::drop_link`
(`crates/fe-remote-client/tests/reconnect.rs:96`), at `serving.join()`, right after the daemon has
started a session. The server log ends at "session X for test /project" with no "lost its link".
It has hung at the first, second and third `drop_link` in different runs. So the daemon's
`serve_link` (`crates/tenmoku-server/src/server.rs:277`) misses a link cut that comes very soon after
a session starts, or the test cuts the link in a way the daemon can't see.

## Fix

Find which side is wrong first.

- **If `serve_link` misses a real link loss**, the fix is in production code: a daemon that never
  notices a lost link leaks the session. Block (`rgt task block --note`) to have this card retyped
  as a bugfix with a regression test that makes the cut-right-after-session timing happen on demand.
- **If only the test's cut is invisible to the daemon**, fix `reconnect.rs` alone. Prove it with the
  test passing a 500-run stress under load (`--stress-count 500`, 30 s timeout), listed in
  Implementation notes.

Either way the test must fail fast rather than hang: bound the `join` wait so a miss fails in seconds
with a clear message.

## Implementation notes

- Changed `InProcess::drop_link` in `crates/fe-remote-client/tests/reconnect.rs`: the wait for the serving thread is now bounded at 20 s and panics with "the daemon's serve_link did not see its link cut within 20 s", so a miss fails in seconds instead of hanging to the 600 s runner timeout.
- **Root cause not found.** I could not reproduce the hang, on this change or on the unmodified test. The unmodified test passed 300 sequential stress runs, then about 2,400 runs of `a_stale_token…` across 24 parallel shells, then about 1,600 runs of the whole `reconnect` binary across 40 parallel shells with 12 busy-loop burners. Reading `serve_link`, `Mux::accept`/`wait_lost`, `read_loop` and `socket_link` showed no path that misses an EOF (`shutdown(Both)` on a cloned socket is sticky), so I have no evidence that `serve_link` misses a real link loss. I did not change `server.rs`.
- C1 evidence: `cargo nextest run -p fe-remote-client --test reconnect --stress-count 500` with a 30 s slow-timeout (terminate-after 1), under 12 busy-loop burners on a 12-core box, gave 500/500 iterations passed with no timeout. That run proves the test no longer hangs silently, not that the underlying race is gone. If the flake recurs, the new panic message identifies it in seconds and the card should be retyped as a bugfix.
