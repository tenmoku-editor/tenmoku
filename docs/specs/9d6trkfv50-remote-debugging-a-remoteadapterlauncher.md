---
task_uid: "01m9na3ssfnp6cby9d6trkfv50"
task: "T534"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "`RemoteAdapterLauncher` implements fe-dap's AdapterLauncher: a stdio adapter is spawned through ProcessHost; for AdapterTransport::Tcp and Port it opens a relay channel to the host's loopback port and hands fe-dap that stream (crates/fe-remote-client/tests/remote_dap_launcher.rs with fe-dap's fake adapter fixture)"
    required: true
    manual: false
---

# Remote debugging: a RemoteAdapterLauncher for fe-dap over ProcessHost, with TCP and port adapters reached through the protocol's relay (remote 6c) (Mac T2070)

# Remote debug adapters (remote 6c)

D § 5 (fe-dap AdapterLauncher at launcher.rs:131, the TCP relay), § 8 (the relay mechanism, card 10a). debug_session.rs is in blocked T1878's scope.
A debug session ended by a lost link ("Debug session ended: the connection to neon was lost") is T1991.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- `fe_remote_client::RemoteAdapterLauncher` (`crates/fe-remote-client/src/dap_launcher.rs`, unix as `remote` is). Stdio adapters start through T533's `RemoteLauncher` as it is (the `AdapterSpec` as a `ServerSpec`), so command lookup and `PATH` follow a language server's on the host; a not-found is reworded with fe-dap's `dap-adapter-not-found`.
- Tcp: `${port}` is a random port in 49152–65535 (`ADAPTER_PORTS`) that the host can't connect to on `Open{Tcp}` (lead's decision (a)); up to 16 tries. It has `LocalLauncher`'s documented race. The `Open{Tcp}` is then retried with fe-dap's `connect_within` while the adapter's stdout and stderr are drained (`connect_draining`), and fe-dap gets the relayed channel.
- Port(p): the same retried `Open{Tcp}`; the handle is fe-dap's `Connection` over a closer that drops the channel both ways.
- Reused and extended, per the widened scope:
  - fe-dap `launcher.rs`: `connect_within` made public; `connect_draining` factored out of `LocalLauncher::connect`; `Connection`/`Closing` made public and built over any closer (`Connection::new`, `Connection::watch`). `LocalLauncher` uses them unchanged in behaviour.
  - fe-remote-client `remote/forward.rs`: `open_tcp` + `TcpOpening::wait` factored out of `Accepting::opened`, which forwards and the launcher both call. `TcpFailed::Refused` tells the host's failed connect from a lost link.
  - `remote/process.rs`: `Channel`, `ChildIn`, `ChildOut` made `pub(crate)` for the relayed channel's bytes, plus `Channel::close`.
- Follow-up (lead's decision (b)): choosing `RemoteAdapterLauncher` in `DebugHost::launcher` (`crates/fe-workbench/src/debug_session.rs:179`) for a remote window needs the link's `RemoteHost`, which only `remote_window.rs` reaches (`ready_host`, `remote_window.rs:914`, private; a window's `HostSet` is `PendingHost`s with no `Conn`, `remote_window.rs:2115`). The adapter registry also looks bare commands up on this machine's login shell (`debug_session/launch.rs:38`), which a remote window would need to ask the host. Neither is done here.
- Review round 1: the free-port search runs off-thread and a cancel returns at once (F1); a relay the host ends `Cancelled` reads as `ConnectionReset`, so a Port adapter's `exited` resolves (F2, `Relayed` in dap_launcher.rs).
- Test helpers copied, for a follow-up to move into `crates/fe-remote-client/tests/common/mod.rs`, which is outside this card's scope along with the suites that hold the originals (F3):
  - `root` (`tests/remote_dap_launcher.rs:77`) and `read` (`:121`) copy `tests/remote_lsp_launcher.rs:46` and `:106`.
  - `relay_to_fake` (`tests/remote_dap_launcher.rs:141`) is `relay_to` (`tests/remote_lsp_launcher.rs:465`) for fe-dap's fake: one FIFO bridge taking the fake's `AsyncRead`/`AsyncWrite` would serve both.
  - `withholding` (`tests/remote_dap_launcher.rs:44`) is `withholding` (`tests/port_forward.rs:644`), returning a launcher over the connection.
- The carried T496 F2 finding (launch.rs PID key) is not addressed: launch.rs wasn't touched.
