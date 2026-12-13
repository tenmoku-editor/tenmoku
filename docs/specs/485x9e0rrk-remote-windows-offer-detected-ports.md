---
task_uid: "01m9nhxzs5n9kek2485x9e0rrk"
task: "T2490"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A remote window that connects forwards each remote.ports entry and raises the detected-port toast for a listener started on the host; after a lost link the next connection does both again (crates/fe-workbench/src/tests/remote_port_toast.rs)"
    required: true
    manual: false
---

# Remote windows offer detected ports: RemoteLink makes a Forwards (forwarding remote.ports) and a RemotePorts on each connection and drops them on disconnect (T2066 follow-up)

# Remote windows offer detected ports (remote 10b wiring)

T2066 built detected ports end to end except the window: `remote_ports::RemotePorts` (takes `remote_ports::reports(host.listening_ports())` and a `Forwarder`) exists but nothing makes one, and `remote.ports` is read by nothing (D § 8, T440's note). See docs/decisions/jmj5zrawq1-detected-ports.md, "Open questions" 2.

Wire it in `remote_window.rs`'s `RemoteLink`: on `connected`, a `Forwards` over the link's `Conn` with every `remote.ports` entry forwarded, and a `RemotePorts` over the link's `listening_ports()` subscription, toasting in the link's first window; both dropped on `disconnected` and made again on the next connection. Remove `remote_ports`' `dead_code` allow.

## Scope note (lead, 12-13)

Put the new tests in `crates/fe-workbench/src/tests/remote_port_toast.rs` (T2066's file, already registered in `tests/mod.rs`) rather than a new test file. `src/tests/mod.rs` is out of scope so this card can run beside T2320, which holds it.

## Respec (lead, 12-13 ~01:25Z)

C2 (no dead_code allow on `mod remote_ports;`) moves to T2491: that allow sits in `src/lib.rs`, which T2320 holds, and a scope add would park this card behind it. Leave lib.rs as it is and finish with C1 alone.

## Implementation notes

- `RemoteLink` holds the connection's `Ports`: a `RemotePorts` whose
  forwarder owns the `Forwards`. It's made in `connected` if there's none,
  so a resumed link keeps its listeners and the ports already offered, and
  dropped in `disconnected` (or for a fresh session).
- Ports `remote.ports` forwards aren't offered. The toasts move to the next
  window as the first closes.
- `remote_ports::reports` now takes the subscribe call and runs it on its own
  thread: `listening_ports()` waits for the host's first report.
- `RemotePorts::declare` is `cfg(test)` until T2491 calls it.
- `lib.rs` (outside this card's scope) still has the `dead_code` allow on
  `mod remote_ports`. It should become `#[cfg(any(unix, test))] mod
  remote_ports;`, which builds with no warnings.
- Reused: `Forwards`, `RemoteHost::listening_ports`, `RemotePorts`, and the
  `Served` test daemon. The wiring tests repeat two small private helpers of
  `tests/remote_reconnect.rs`: cutting a link (`drop_link`, line 80) and an
  echo listener (inline in `a_forwards_listener_stays_across_a_reconnect`).
  Both could be shared from `tests/remote_window.rs`.
