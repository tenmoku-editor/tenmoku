---
task_uid: "01m9yqx5qhe9bjzw15rr1ayed9"
task: "T546"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "At the stream level, an adapter's stdio stream that resumes with Gap ends its debug session with 'Debug session ended: the connection to neon was lost' (DAP has no resync), including when a transport error is seen while the session drains after the adapter exits (host-aware adapter discovery is carried to Mac T2524)"
    required: true
    manual: false
  - id: "C2"
    text: "A gapless resume keeps the session going, with requests in flight completing"
    required: true
    manual: false
  - id: "C3"
    text: "An adapter reached over a TCP relay loses its connection with the link (relays don't resume) and its session ends with the same message; the relay's listener stays"
    required: true
    manual: false
---

# A remote debug session ends with 'the connection to <host> was lost' when its adapter's stream has a gap or its TCP relay drops (remote phase 9, D § 7) (Mac T2344)

# A remote debug session ends with 'the connection to <host> was lost' when its adapter's stream has a gap or its TCP relay drops (remote phase 9, D § 7)

Split from T1991 (rev 4), part 16. D § 7 Overflow (*Debug adapter*) and TCP relays; D § 11 Tasks, runs, tests, debug row.

Needs T2070 (RemoteAdapterLauncher, `crates/fe-remote-client/src/dap_launcher.rs`) and part 14. Before readying, compare with T2070's landing `--stat`. T1864 and T1866 (blocked) also edit debug_session.rs.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- `RemoteAdapterLauncher` wraps an adapter's output (stdio, and the TCP relay's channel) in `LinkLost`: a read error (an unwatched gap fails reads, per `ProcessIo::stdout_link`'s contract) becomes a `ConnectionReset` carrying `RemoteAdapterLauncher::LINK_LOST`. A gapless resume needs no handling: reads just continue.
- `Workbench::link_lost_host` (debug_session.rs) turns a `Transport` failure with that text, in a remote window, into the "Debug session ended: the connection to <host> was lost" toast.
- Tests simulate the stream with a wrapper around fe-dap's fake adapter (remote_debug_gap.rs); the launcher's mapping has a unit test. Nothing in the workbench yet wires RemoteAdapterLauncher into DebugHost, so no real-server gap test exists here. A TCP adapter reached by `Port` goes through `Connection::watch`, which ends as adapter-exited rather than this message.
- Wiring (respec): `remote_window::adapter_launcher` gives a remote window (one with a link) a `RemoteAdapterLauncher` over its host's connection, or a refusing launcher while not connected; `Workbench::adapter_launcher` (debug_session.rs) picks it ahead of the app's `DebugHost` launcher, which local windows keep. Tested through a remote window (`connect_remote` via `window_on`) and a local one. The gap tests still use a stand-in stream with no link (falls back to the app's launcher), as a real gap needs the host's 8 MiB overflow.
- Reused `tests::remote_window::{Served, window_on}`, `debug_commands::trusted`.
- Follow-ups outside this scope: (1) host-aware adapter discovery for remote windows: `launch_debug` (debug_session.rs) still resolves adapters through the local registry and rewrites commands to local absolute paths; (2) fe-dap's `session/actor.rs` `drain_after_exit` discards a read error seen while draining after the adapter exited, so an adapter that exits while disconnected can report AdapterExited rather than the lost-connection message.
- F1 carried to Mac T2524 (host-aware adapter discovery through the registry; C1 is narrowed to the stream level).
- F2: `drain_after_exit` (fe-dap session/actor.rs) now returns a read error seen while draining (not a stream cut short, `UnexpectedEof`), and an exit the session didn't ask for then ends as `Failed(Transport)` instead of `AdapterExited`, as when the read is seen first. This also covers a TCP relay that fails as its adapter's process goes. The earlier follow-up (2) above is done.
- F3: an adapter's stdio stream maps only a gap (`InvalidData`) to the lost-connection error (`Scope::Stdio` in dap_launcher.rs); a `BrokenPipe` from an adapter that closed stdin or exited mid-write passes through, so the session reports the exit. A relay's failures (`Scope::Relay`) all map, as relays don't resume. Test: `dap_launcher::tests::an_adapter_that_exits_mid_write_is_not_a_lost_link`.
- Checked: with the actor.rs change reverted, both exit-first tests fail; with it, they pass.
