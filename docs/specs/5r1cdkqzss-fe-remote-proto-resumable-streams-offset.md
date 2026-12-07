---
task_uid: "01m97yhm5bm6q8ev5r1cdkqzss"
task: "T848"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A stream channel's data is Chunk{offset: u64, bytes}; the receiver delivers bytes only from whole frames at its recv_next, drops a duplicate below it, and fails the channel as a protocol error on a jump past it (tests/stream_resume.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "Credit on a stream channel carries the receiver's recv_next; the sender keeps every byte until an acknowledgement covers it: at most the window plus a quarter-window grant while the link is up, up to the channel's cap (given when the stream is made) while it's down"
    required: true
    manual: false
  - id: "C3"
    text: "Resume: Hello.resume lists the client's recv_next per stream channel and Welcome.streams the server's; each side resends from the other's; with the testing transport cutting the link at a frame boundary and inside a frame, client-to-server and server-to-client (4 cases), the bytes delivered equal the bytes sent, none duplicated or missing"
    required: true
    manual: false
  - id: "C4"
    text: "Overflow: a sender whose buffer passed its cap answers StreamResume::Gap{lost} with the exact count lost; credit restarts at the window with resent bytes counted against it"
    required: true
    manual: false
  - id: "C5"
    text: "Request channels and TCP relays don't resume: a cut ends them with Lost as today; the existing mux_* tests pass unchanged (body_roundtrip updated for the new bodies)"
    required: true
    manual: false
  - id: "C6"
    text: "testing/delayed.rs can cut the link at a chosen byte offset in either direction, alongside its latency injection"
    required: true
    manual: false
  - id: "C7"
    text: "No stall at the cap (review 1mxkt3 F8): consuming data acknowledges it even while other events remain in the inbox, whenever the sender may be waiting at its cap, so a cap-blocked sender learns of freed space as soon as enough bytes are consumed; tests/stream_resume.rs a_capped_sender_resumes_while_unread_data_remains passes: with a two-chunk cap and two chunks unread, the receiver consumes one and then waits for the sender's next message, and the sender sends it"
    required: true
    manual: false
---

# fe-remote-proto resumable streams: offset-numbered stream data, acknowledging credit, a capped resend buffer, and the resume exchange with Gap, tested by cutting the link mid-frame (remote phase 9, D § 7) (Mac T2332)

# fe-remote-proto resumable streams: offset-numbered stream data, acknowledging credit, a capped resend buffer, and the resume exchange with Gap, tested by cutting the link mid-frame (remote phase 9, D § 7)

Split from T1991 (rev 4), part 4: the protocol half of D § 7 "Resumable streams" (offsets, acknowledgement, resume, overflow). Phase 9 in D § 13. The parent's "injected latency/loss/disconnect tests in the loopback transport" land here, as the cut transport later parts use.

`Hello.resume`, `Resume`, `StreamOffset`, `StreamResume::{From, Gap}` already exist in control.rs; nothing fills them. `Credit { bytes }` is built in mux/mod.rs (~531) and mux/state.rs (~448) only. The resend buffer and the per-channel stream state go in a new `src/resume.rs`; the mux hands a stream channel's state from one link to the next.

No server or client wiring here: the server keeps ptys in part 5 (tenmoku-server), the client resumes in part 6. T2308 (ready) also edits mux/mod.rs and mux/state.rs; whichever lands second rebases.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Lending note (Mac lead, 12-07)

Keep `mux.stream(chan)` unchanged and add a new constructor for the capped resend buffer. Changing stream's signature would need tenmoku-server/src/forward.rs, fe-remote-client forward.rs and pty.rs, which are out of scope. The scope copies the landed T2308 (mux/mod.rs, state.rs). Dependency Mac T2329 is on helium main as f1f08b950 (T515).

## Known limits

- The testing link (`testing/delayed.rs`) still has three robustness gaps in its cut handling: shutdown tied to the writer pump's life (review F12), timeout retries on uncut links (F14), and a whole buffer dropped at a cut where a prefix would have arrived (F15). The cut tests in this card pass as written. Fixing those gaps is follow-up T854.

## Implementation notes

**Shape.** `Mux::stream(chan)` is unchanged and its channels stay opaque (the existing `mux_*` tests send raw bytes on them). The new constructor is `Mux::resumable(chan, cap) -> ResumableStream`; only its channel carries `Chunk { offset, bytes }` bodies and acknowledging credit. Both ends must make the channel resumable, as both are one build. `ResumableStream::handle()` gives a cloneable `ResumeHandle` for the code that reconnects: `offset()` for `Hello.resume`, `answer(peer_recv_next)` for `Welcome.streams` (`withdraw_answer()` if the handshake then fails), and `Mux::resume(&handle, StreamResume)` takes the stream up on the next link (the server passes `StreamResume::From` the client's offset). The reader gets `StreamEvent::{Data, Gap(lost), End}`, a new enum, since adding a variant to `Event` would break exhaustive matches in tenmoku-server's pty.rs.

**Two positions (review F3, F1).** A receiver keeps `arrive_next` (the next byte to arrive, which orders chunks on a link: C1's delivery rule) and `recv_next` (the next byte the reader hasn't taken). `recv_next` is what `Credit.recv_next` acknowledges and what the resume exchange carries. The sender keeps a byte until the reader has taken it. So a resume can drop what arrived unread and have it sent again: the inbox never holds more than one link's window, however many resumes happen while the reader stalls. The C2 bound still holds while the link is up: grants only come as the reader takes data, so what's unacknowledged is what's in flight plus what's unread, within the window. `offset()` and `answer()` record the position they advertise, and the resume computes where the peer's resend starts from that record. Anything read on a not-yet-dropped old link after the Hello is dropped as duplicates, and only the bytes between what was read and the resend's start are delivered as a gap.

**State.** `src/resume.rs` holds the link-free part: `ResendBuffer` (kept chunks, ack, cap, the pinned answer) and `StreamState` (both positions, the advertised offset, inbox, closed_in, finished, stopped, failed, epoch, `restart_receiving`), plus `arrival()` (deliver at arrive_next, drop a duplicate below it, error on a jump or a straddle). The mux side is a `Seat` in mux/stream.rs: the state behind its own mutex, plus a `Weak` to the mux it's on. Lock order is mux, then seat; a seat's lock is never held while a mux's is taken. The handle's operations read the seat's link, take that mux's lock, then the seat's, and retry if the stream moved. `credit_frame` reads the seat's `recv_next`, so it is never called with a seat lock held.

**Wire changes.** `Credit` gains `recv_next: Option<u64>` (`Some` only on resumable channels). `StreamResume::Gap` gains `recv_next`. A Gap tells the client where the server's output resumes, but the client still has to resend its own input (pty keystrokes) from the server's `recv_next`, which `Gap { chan, lost }` alone didn't carry. Nothing outside the crate built either type.

**Caps (review F2, F6, rounds 1 and 2).** While the link is up, a chunk joins the resend buffer only once it has credit to go. A buffer that may drop its oldest (the server's, `Overflow::DropOldest`, with no answer standing) can run past the cap on the link: when the link drops it is trimmed to the cap at once, and as new output comes it drops its oldest whole chunks past the cap. The resume answers with a `Gap` of exactly `base - client_recv_next`. A buffer that may not drop (`ResendBuffer::can_trim` is false) never grows past the cap, on the link or off it, so a cut never leaves it over and there is nothing to trim at detach. This applies to the client's buffer always (`Overflow::Refuse`), since D § 7 keeps client input at "at most a window" and `Hello.resume` can't report a client-side gap. It also applies to the server's while an answer stands. While attached, a send that would pass the cap waits for acknowledgements (`try_send` gives `Full`). While detached, the send fails with the new `MuxError::Overflow`. A send larger than the whole cap fails at once. Every read that moves `recv_next` is acknowledged at once, as a `Credit` that carries the new position (zero bytes when no quarter-window grant is due), even while more is still unread (C7, review F8). The receiver can't tell whether its peer is held at a cap smaller than a quarter window, so it never withholds an acknowledgement. That costs one small frame per chunk read on a resumable channel. `answer()` drops nothing (review F18). It works out where the resend would start with the cap applied, reports the Gap from that, and records the promised start. On a link still up every byte is kept until acknowledged, so a withdrawn answer costs nothing. What the answer counted lost goes once the link is down (at detach) or at `resume()`. While the answer stands, a send that would take the bytes from the promised start past the cap is refused (waits while attached, `Overflow` while detached), so the count and the cap both hold through the handshake, whether the old link is down or still looks up.

**Resume.** `resume()` acknowledges what's below the peer's `recv_next` and resends everything kept from there. An acknowledgement that covers chunks the resend hasn't queued yet moves the resend past them (review F16): a reader that read further on the old link than its advertised offset acknowledges past the resend, and the stream would otherwise never count as caught up. The new mux's credit starts at the window, and the resent chunks are charged against it. A sender blocked on the old link's credit is woken to look again. A resume can take a stream from a link that hasn't noticed it dropped; the old mux ignores the stream from then on. Frames the peer sent on the new link before `resume()` sit in the ordinary unclaimed route, and `attach` replays them through the chunk path. Credit for what was read goes back only to the link it came on (the `epoch` tag). An `End` is re-sent on each resume. A duplicate that arrives after the reader took the first flushes the link's owed credit (review F4); a cut that loses the End's acknowledgement is covered because the resume itself acknowledges up to the reader's `recv_next`.

**Drop and cancel (review F5).** A stream dropped while the link is down can still be resumed through its `ResumeHandle`. Its kept data and End go out, what arrives is acknowledged and discarded, and its Cancel is re-sent on every link until the peer's End comes. A Cancel that arrives while the resend is waiting for credit stops the resend and then pumps, so an End already given goes at once (review F17). So a Cancel lost in a cut, whether queued on a link that then dropped or never sent, isn't lost for good.

**Failure.** A bad chunk (undecodable, a jump past `arrive_next`, a straddle, data after End, an ack past what was sent) fails the stream: what came whole before it can still be read, then `End(Error(InvalidData))`. It never resumes (`answer`/`resume` give `MuxError::Resume`), and the link is lost as a protocol error, as with any other.

**Cut transport (review F7, F9, F10).** The cut extends `delayed.rs` rather than adding a second transport. `testing::cut(latency, Cut { direction: Out | In, at }) -> (ours, theirs)` returns a connected socket pair, with `ours` delayed and cut. On unix the pair is a Unix-domain socket pair; elsewhere it is loopback TCP. A TCP close with inbound bytes unread resets the connection and drops what it hasn't sent yet, which lost delivered bytes under load. A Unix-domain send lands in the peer's queue at once, so that can't happen. It builds the connection itself instead of wrapping any `Link`, because a cut has to reach the OS. A type-erased `Box<dyn Read>` blocked in `read` can't be woken (F10), and `Link` (link.rs, outside the scope) has no way to close one.

A cut drops the link at one moment, T: when the `at`-th byte arrives, counting the capped rate and the latency (review F9, F11, F13). An inbound cut is scheduled once the relay has read that byte. An outbound cut is scheduled in `write()`, stamped by the bytes up to the offset alone, since bytes past it never cross and take no time. Until T, both directions carry traffic as usual: writes are accepted, the relays keep reading, and bytes either way that arrive by T are delivered. Anything that would arrive later is lost on the wire, including inbound bytes already queued in the reader relay. Writes fail only once T has passed. At T the writer's pump shuts the socket down both ways. The pump writes with a short socket send timeout and retries until T, so a peer that has stopped reading can't keep it from the cut (F12). The shutdown wakes a relay blocked reading, every copy of the socket closes, the peer reads the end, and its later writes fail. A peer whose bytes were unread at the close may see a reset after the bytes it was sent, as from a real dropped connection. `delayed()` behaves as before.

**Reused.** The mux's send queue (`Outq`, `Out`, `push`, `purge`), `SendChan` credit, condvar and wakers, `RecvWindow` (`arrive`/`consumed`), `Locked::wait`, `state::register`, `encode_end`/`end_frame`, the unclaimed-route holding and its caps, `testing::RawPeer`, `testing::location` and `testing::serve`, and `delayed.rs`'s `Wire` and relay threads.

**Deferred to T854.** Review 21s9ve's F12 (cut shutdown tied to the writer pump's life) and F14 (timeout retries on uncut links) are disputed, citing this spec's Known limits and follow-up T854; F15 (a prefix lost under bandwidth limiting) was already marked follow-up by the review and went to T854 too. `testing/delayed.rs` is left as of 0f25d775b here.

**For parts 5/6.** The server should call `withdraw_answer()` on each handle it answered for if `Mux::server` then fails. While an answer stands, the server's producer sees `MuxError::Overflow` past the cap and decides what to do with that output: those bytes never enter the stream, so its offsets stay exact.
