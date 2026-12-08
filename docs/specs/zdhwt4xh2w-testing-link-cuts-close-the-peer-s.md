---
task_uid: "01m9bqtgwr0r8dwqzdhwt4xh2w"
task: "T875"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "A peer's write after a cut fails on every platform, not only Linux: the cut closes every descriptor of our end (not only shutdown), and tests/delayed_link.rs a_cut_closes_after_the_pump_exits, a_cut_closes_during_partial_writes, a_peer_reading_after_the_cut_gets_all_that_arrived and tests/stream_resume.rs an_outward_cut_closes_the_connection_for_a_peer_still_writing, an_inward_cut_ends_the_link_though_the_peer_stopped_reading pass on Linux (macOS is run by the Mac lead, see the spec)"
    required: true
    manual: false
  - id: "C2"
    text: "No test in tests/delayed_link.rs or tests/stream_resume.rs can hang: every blocking wait has a deadline that fails the test with a message within 60 s (the_cut_transport_delivers_exactly_the_bytes_before_the_cut_either_way included)"
    required: true
    manual: false
  - id: "C3"
    text: "What T848/T854 settled still holds: every test in tests/delayed_link.rs and tests/stream_resume.rs passes, 20 of 20 runs alone and 20 of 20 under load: cargo nextest run -p fe-remote-proto --test delayed_link --test stream_resume"
    required: true
    manual: false
---

# Testing link cuts close the peer's writes on macOS too: close every descriptor at the cut, deadlines on the cut tests (fix for T848+T854) (Mac T2332)

# Testing link cuts close the peer's writes on macOS too (fix for T848+T854, Mac T2332)

The Mac gate (stack 304, full nextest workspace run, fseventsd fresh so not load) failed deterministically in
fe-remote-proto; Mac T2332 (= helium T848 + T854) was dropped from the stack and comes back with this card.
Full log: ~/coordination/gate-stack-304-r1.test.log (rg the test names).

Failures on macOS:
- delayed_link `a_peer_reading_after_the_cut_gets_all_that_arrived`: delayed_link.rs:153
  `assertion failed: theirs.writer.write_all(b"late").is_err()`
- delayed_link `a_cut_closes_after_the_pump_exits` (delayed_link.rs:45) and `a_cut_closes_during_partial_writes`:
  "the peer can still write"
- stream_resume `an_outward_cut_closes_the_connection_for_a_peer_still_writing` (stream_resume.rs:1125) and
  `an_inward_cut_ends_the_link_though_the_peer_stopped_reading` (stream_resume.rs:1216): "the peer can still write"
- stream_resume `the_cut_transport_delivers_exactly_the_bytes_before_the_cut_either_way` hangs to nextest's 600 s
  timeout.

## Likely cause

`testing::delayed::Ends::sever` closes the cut link with `socket.shutdown(Shutdown::Both)` on a clone of our end of a
Unix-domain pair (src/testing/delayed.rs, the `closer`). On Linux a peer write to an AF_UNIX socket whose other end
has shut down its read side fails at once with EPIPE. On macOS it can still succeed: the peer's write only fails
once every descriptor of our end is closed. Our end stays open through the `closer` Arc (held by every `Ends` clone)
and the reader relay thread's `inner`.

## What to do

- Make the cut close our end of the connection for real at `T` (e.g. take the socket out of the `Ends` so that, after
  the shutdown, the last descriptor is dropped: the closer's and the relay thread's), so a peer write after the cut
  fails on macOS as on Linux. Keep what T848/T854 settled: a Unix pair where there is one (data already sent to the
  peer's queue survives our close), the prefix before a cut delivered, nothing after it, the cut independent of the
  writer pump.
- If something about a platform can't be made to fail at once, assert what both platforms guarantee instead (e.g. a
  write fails within the deadline), never a Linux-only timing.
- No test in tests/delayed_link.rs or tests/stream_resume.rs may hang: give every blocking wait (joins, reads to end,
  writer threads in `through_cut`) a deadline that fails the test with a message, well under nextest's slow-timeout.

## macOS

Helium can't prove macOS behaviour. Before batching, the lead pushes the branch as ci/* and asks the Mac lead to run
`cargo nextest run -p fe-remote-proto --test delayed_link --test stream_resume` there; the Mac lead runs them again
before landing.

## Implementation notes

- The cut takes the closer's descriptor out of its shared slot, shuts the socket down and drops it; the relay's goes as the shutdown wakes it. The peer's reader holding the link no longer keeps the socket open (the macOS hang in `through_cut`). A peer write right at `T` may still succeed until the relay has dropped, so the tests assert that writes fail within a deadline.
- New fixture `testing::watchdog` (no existing one in the repo) bounds every test in the two files to 50 s; `through_cut` reuses `within_10s` for its writer join.
- T854 F3: an empty write returns `Ok(0)` and sends nothing.
- macOS behaviour is not verified here (Linux only).
