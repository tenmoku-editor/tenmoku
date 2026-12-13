---
task_uid: "01m9nmea8skrxr9c3sz58entxc"
task: "T535"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "ResumableStream::hang_up_signal() gives a handle another thread waits on, without holding or reading the stream. It stops when the peer ends its direction or cancels, or when the stream is dropped; release() ends waits with false, as StopSignal does. Tests: stream_hang_up::the_peers_end_stops_an_unread_stream, stream_hang_up::the_peers_cancel_stops_it"
    required: true
    manual: false
  - id: "C2"
    text: "A lost link does not stop it, and an End or cancel arriving on the link a resume took up does: stream_hang_up::a_cut_link_is_not_a_hang_up"
    required: true
    manual: false
---

# ResumableStream gets a hang-up signal for the peer's End or cancel (Mac T2477)

T2333 review F3 (medium), a Known limit there: when a pty channel is a ResumableStream, the pty misses the client's End or cancel unless something reads the channel, so the pty is never hung up. Stream already has hang_up_signal/StopSignal for this (stream.rs ~363-440). Give ResumableStream the same, following its seat across links. If StopSignal can be extended for this, extend it rather than adding a parallel type (AGENTS.md). Wiring it into tenmoku-server pty.rs is not part of this card.
Requested by helium's lead (T901 = Mac T2333), 12-10 17:45Z.

## Implementation notes

Extended `StopSignal` (stream.rs) rather than adding a type: it now watches either a mux route or a resumable stream's `Seat`, so `ResumableStream::hang_up_signal()` follows the seat across links. Seat signals ignore a lost link. The seat's `Cancel` arm (state.rs) now wakes the seat's condvar, which it didn't before.
