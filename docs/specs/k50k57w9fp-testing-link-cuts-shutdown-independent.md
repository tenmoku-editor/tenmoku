---
task_uid: "01m98vz8m73e94axk50k57w9fp"
task: "T854"
rev: 4
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "A cut link closes its socket at the cut even after the writer pump has exited (the peer closed its read half first) and even while writes keep partly succeeding: tests/delayed_link.rs a_cut_closes_after_the_pump_exits and a_cut_closes_during_partial_writes pass"
    required: true
    manual: false
  - id: "C2"
    text: "An ordinary delayed link (no cut) whose writer returns WouldBlock or TimedOut ends as write_all did, and dropping it doesn't hang: tests/delayed_link.rs a_timeout_ends_an_uncut_link passes"
    required: true
    manual: false
  - id: "C3"
    text: "Under bandwidth limiting, the part of an opposite-direction buffer that arrives before the cut is delivered and the rest isn't: tests/delayed_link.rs a_buffer_crossing_the_cut_delivers_its_prefix passes"
    required: true
    manual: false
  - id: "C4"
    text: "tests/stream_resume.rs an_outward_cut_still_carries_what_arrives_before_it_inward is deterministic: the 100 kB write goes through slow()'s 100 kB/s shaper (the run takes about 1 s, never 0.01 s), theirs.reader gets exactly pattern(100_000) and ours.reader exactly b\"early\"; it passes 20 of 20 runs alone and 20 of 20 under load (it fails about half the time alone on macOS, see the spec)"
    required: true
    manual: false
  - id: "C5"
    text: "A peer reading a buffer whose first byte is due after a future cut does not see EOF early: the delayed reader waits until the cut before returning a zero-length prefix (review F2 of rev 3), and a test in tests/delayed_link.rs reads such a buffer and checks the read direction stays open until the cut"
    required: true
    manual: false
---

# Testing link cuts: shutdown independent of the writer pump, retries only for cut links, the prefix before a cut delivered (follow-up of T848 F12/F14/F15, Mac T2332)

# fe-remote-proto testing link: cut shutdown independent of the writer pump, retries only for cut links, the prefix before a cut delivered

Follow-ups from review of T848 (Mac T2332), review round 3 of its respecced revision: F12, F14 and F15 medium, all in `crates/fe-remote-proto/src/testing/delayed.rs`, the testing transport that cuts a link at a chosen byte (T848 C6). T848 landed them as a Known limit.

- **F12.** Cut-time socket shutdown depends on the writer pump being alive. If the peer closes its read half, an outbound write fails and the pump exits before a cut is scheduled. Inbound bytes can then schedule a cut with no thread left to shut the socket, so the peer keeps writing and the connection doesn't close as specified. The timeout also checks the deadline only after a failed write, so a run of successful partial writes delays shutdown past the cut. Make the shutdown independent of the pump's life and progress.
- **F14.** The retry loop also applies to ordinary delayed links, which have no cut deadline. An underlying writer returning WouldBlock or TimedOut now retries forever, where it used to end as write_all did, and dropping the delayed writer hangs joining the pump. Limit timeout retries to cut links, whose shutdown is enforced separately.
- **F15.** With bandwidth limiting, each write or socket read gets one arrival time for its whole buffer. If an opposite-direction buffer is still in flight at the cut, the relay drops it whole, though a prefix would have arrived before the cut. Represent transmission intervals or split buffers so the prefix arriving by the cut is delivered.

## macOS failure of the outward cut test (Mac report, 12-08 03:40Z)

The Mac lead dropped T848 (Mac T2332) from Mac stack 302, because fe-remote-proto `tests/stream_resume.rs`
`an_outward_cut_still_carries_what_arrives_before_it_inward` fails about half the time *alone* on macOS
(`cargo nextest run -p fe-remote-proto --test stream_resume an_outward_cut_still_carries_what_arrives_before_it_inward`, 10 runs):

- Failing runs take 1.07 s; the assertion at stream_resume.rs:1186 (`theirs.reader` == `pattern(n)`) fails. The Mac reads
  the data as "0..250 then 0..29 again", but `pattern` wraps at 251, so that is the normal pattern: compare lengths and
  the first differing offset (missing or doubled bytes around the cut, or a short read) before deciding.
- Passing runs take 0.01 s, too fast for 100 kB on the 100 kB/s `slow()` link, so in those runs the shaper or the cut
  isn't applying (likely a timing or socket-buffer difference: macOS socket buffers are smaller, and `ours.writer.write_all`
  on the test thread can block or complete differently).

This is the same area as F15 (one arrival time per buffer under bandwidth limiting). Reproduce it on helium with a sleep,
a slower shaper or smaller socket buffers, find the cause in `testing/delayed.rs` (or in the test, if the test is what is
wrong), fix it, and prove the test with 20 of 20 runs alone and under load. The fix goes back to the Mac together with T848.

## Implementation notes

- A cut link has no writer pump. The wrapped end's writes reach the peer's
  reader (a `DelayedReader`) through the stamped channel, so the prefix and the
  end of the link depend only on the cut time. The socket pair carries only the
  peer's writes, and a thread started when the cut is scheduled shuts it then.
- macOS failure: the pump wrote the whole buffer at the cut and gave up on the
  first 5 ms write timeout, so a peer reading later got only what the socket
  buffers held. Reproduced on Linux with `n = 600_000` and a 200 ms sleep before
  reading `theirs`; `a_peer_reading_after_the_cut_gets_all_that_arrived` pins it.
- The Mac report's 0.01 s passing runs were not reproduced: the test sleeps
  100 ms, and now asserts it takes at least 1.05 s.
- Only `delayed` links have a pump, which ends as `write_all` does (no retries).
- A buffer crossing the cut delivers its prefix (`Arrival::by`).
- Reused `DelayedReader` for the peer's end, `Ends`, `spin_until`.
