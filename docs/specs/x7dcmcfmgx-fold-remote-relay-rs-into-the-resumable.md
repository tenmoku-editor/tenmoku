---
task_uid: "01m9wcmdpyf1cngjx7dcmcfmgx"
task: "T539"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "relay.rs is gone and the relayed adapter streams use the resumable Channel"
    required: true
    manual: false
  - id: "C2"
    text: "remote_dap_launcher tests pass"
    required: true
    manual: false
---

# Fold remote/relay.rs into the resumable process Channel (T534 follow-up)

## Goal
T534 added `crates/fe-remote-client/src/remote/relay.rs` (a raw `Channel`, `ChildIn`, `ChildOut`) beside Mac's session-resumable `process.rs` `Channel` (T2063: ResumableStream, Session, On, Listed, follow()). The relayed TCP and port adapter streams of `RemoteAdapterLauncher` (`dap_launcher.rs`) are therefore not resumable across a reconnect.

## Work
Make `dap_launcher.rs` use the resumable channel (or a shared base) and delete `relay.rs`, keeping `tests/remote_dap_launcher.rs` green. Name what was reused in Implementation notes.

## Implementation notes

- `remote/relay.rs` is gone. Its `Channel`, `ChildIn` and `ChildOut` were a second copy of `remote/process.rs`'s. Now there's one `Channel` in `process.rs`, extended rather than copied: its stream is a `Carried`, either a program's `ResumableStream` or a relayed TCP connection's `Stream`. `Channel::relayed` makes the second kind, which `dap_launcher.rs`'s `open` uses. The resume-only parts (handle, session, `Listed` entry, the `Conn` watch) moved into an optional `Resume`. `take_up` follows the session for a resumable channel. For a relayed one, it marks the channel lost once its link is lost. `Channel::close` (relay.rs's) moved over too. `ChildIn`, `ChildOut` and `ChildOut::new` are `pub(crate)`, and `remote/mod.rs` re-exports them from `process`. The program paths of `send`, `recv`, `follow` and `Drop` behave as before.
- Reused: `process.rs`'s `Channel`/`ChildIn`/`ChildOut` (reads, writes, credit waits, link notices), `On`, `follow`, and `fs::ended`.
- Why a relayed stream uses the shared channel but doesn't resume across a reconnect: `OpenTarget::Tcp` (`crates/fe-remote-proto/src/control.rs:145`) has no `resumable` flag, unlike `PtyOpen`/`ProcOpen`. tenmoku-server's relay (`crates/tenmoku-server/src/forward.rs`, `connect`) claims a plain stream, not `claim_resumable`, and drops the TCP connection with the link. Both are outside this card's scope. So a relayed channel isn't listed for `Hello.resume`, and a lost link fails its reads and writes with `LinkError::Lost`, as before. Pinned by the new `a_relayed_adapter_connection_fails_with_its_link_and_waits_for_no_resume`. Making adapter connections session-resumable needs a follow-up across fe-remote-proto (a `resumable` flag on `Open{Tcp}`) and tenmoku-server (keeping the relay and its TCP connection through the session's grace). After that, `Channel::relayed` would take a `ResumableStream` and a `Resume` like a program's channel.
- Seen once in about eight local runs, not caused by this change: `a_tcp_adapter_gets_a_free_host_port_and_is_reached_through_the_relay` failed when the fake's bind got `AddrInUse`. `ADAPTER_PORTS` (49152–65535) overlaps Linux's ephemeral range (32768–60999), so a port that refuses the probe can still belong to an outgoing socket. This is T534's documented free-port race. A test-side fix, retrying the bind on another port, is a possible follow-up.
