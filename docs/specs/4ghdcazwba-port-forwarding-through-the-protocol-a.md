---
task_uid: "01m82tebwwgbs0nm4ghdcazwba"
task: "T440"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Each forward listens on 127.0.0.1:\u003cport\u003e on the client (the same port when free, else the next free one, reported); each accepted connection opens a bulk Tcp channel to the host's 127.0.0.1:\u003cport\u003e and relays both ways; closing either side ends the channel (crates/fe-remote-client/tests/port_forward.rs, crates/tenmoku-server/tests/tcp_relay.rs). Known limit (user-accepted, review finding F8): the client never initiates a cancellation of an Open; the server-side race between publishing Opened and dropping the request at crates/tenmoku-server/src/forward.rs:127 (a Cancel during relay startup can leave a host socket and relay running on a channel the requester never learns) is left to a follow-up card"
    required: true
    manual: false
  - id: "C2"
    text: "No `ssh -L`; the client binds loopback only; listeners outlive a dropped link (connections drop) and are removed on disconnect or window close"
    required: true
    manual: false
  - id: "C3"
    text: "`remote.ports` entries (`3000`, `\"5432:15432\"`) are forwarded on every connect"
    required: true
    manual: false
---

# Port forwarding through the protocol: a loopback listener per forward, Open{Tcp} relay channels, explicit forwards and remote.ports on every connect (remote 10a) (Mac T2065)

# Port forwarding mechanism (remote 10a)

D § 8 ("Mechanism", "Bind scope"), § 2.4 (forwards open bulk channels with the measured window), § 5 (the DAP TCP relay reuses this: card 6c). Design § 6 (Lifetime).
Detection is card 10b; the Ports tab card 10c.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- `fe_remote_proto::relay`: a dynamic channel's `Stream` spliced to a
  `TcpStream`, one thread per direction and one watching the stream's new
  `StopSignal`; both ends of a forward use it. The mux itself is unchanged.
- tenmoku-server `forward.rs`: `Open{Tcp}` to loopback IP literals only, on
  a thread of its own, with a fresh bulk channel per connection.
- fe-remote-client `remote/forward.rs`: `Forwards` over a window's `Conn`,
  `PortSpec` for `remote.ports`; `Conn` tells watchers of reconnects and
  disconnects, and its `Epoch` counts both.
- Choices and their reasons: `docs/decisions/4ghdcazwba-port-forwarding.md`.
