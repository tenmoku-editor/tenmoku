# RemoteAdapterLauncher: plan and scope (T534)

D § 5 and § 8 of `docs/decisions/j8wvgszah0-remote-development.md`.

## Plan

`fe_remote_client::RemoteAdapterLauncher::new(host: RemoteHost)` (unix, as
`remote` is), implementing fe-dap's `AdapterLauncher`:

- **Stdio.** Through T533's `RemoteLauncher` as it is: the `AdapterSpec`
  becomes a `ServerSpec` (name, command, args, env), so the command is
  looked up and started on the host exactly as a language server's is
  (host `which`, the spec's own `PATH`, relative under `cwd`, login `PATH`
  for the program). Its `ServerIo` is the adapter's `AdapterIo`, and its
  `ServerProcess` is wrapped as an `AdapterProcess`. fe-dap's
  `LaunchCancel` fires the fe-lsp one handed to it.
- **Tcp.** A free port on the host for `${port}`, the adapter started the
  same way (stdin closed, stdout handed on as `AdapterIo::stdout`), then
  `Open{Tcp{"127.0.0.1", port}}` on channel 0, retried until it connects,
  the adapter exits, the connect timeout passes, or the launch is
  cancelled, its stdout and stderr drained meanwhile, as `LocalLauncher`
  does. fe-dap gets that bulk channel's stream.
- **Port(p).** Nothing started: the same retried `Open{Tcp}` to `p`. The
  handle's `kill` closes the channel, and `exited` resolves when it ends.

## What reuse needs outside the card's scope

Each of these exists already, private to a file outside the scope. Copying
them would add about 300 lines that drift from the originals.

1. **fe-dap's connect machinery** (`crates/fe-dap/src/launcher.rs`,
   `crates/fe-dap/src/lib.rs`): `connect_within` (launcher.rs:590, the
   retry/deadline/exit/cancel loop), `while_draining` (launcher.rs:499,
   startup output drained and kept), and the Port handle `Connection` /
   `Closing` (launcher.rs:739–797) made public, the handle built over any
   closer rather than a `TcpStream`. `LocalLauncher` keeps using them
   unchanged.
2. **The relay opener** (`crates/fe-remote-client/src/remote/forward.rs`):
   `Accepting::opened`'s `Open{Tcp}` → bulk `Stream` (forward.rs:555–590)
   as a `pub(crate)` function that forwards and the launcher both call.
3. **Byte IO over a channel** (`crates/fe-remote-client/src/remote/process.rs`,
   `remote/mod.rs`): `Channel`, `ChildIn` and `ChildOut` (process.rs:212–355),
   a `Read`/`Write` over a channel's `Stream`, made `pub(crate)` (or moved
   to a `remote/channel.rs`) for the relay's stream, which then goes to
   fe-dap through `blocking::Unblock` as `RemoteLauncher`'s pipes do.

## Open questions

- **A free port on the host.** No protocol op gives one (`LocalLauncher`
  binds `127.0.0.1:0` here). Recommended: pick a random port in
  49152–65535 and take it if the host refuses an `Open{Tcp}` to it, trying
  the next on a connect. That has the race `LocalLauncher` already
  documents (another program may bind it first, which shows as an adapter
  that exited before it listened). The exact alternative is a `FreePort`
  op in fe-remote-proto answered by tenmoku-server, a protocol change.
- **Workbench wiring.** A remote window's `HostSet` is `PendingHost`s
  (remote_window.rs:2115) with no `Conn`, and the link's `RemoteHost` is
  reachable only inside `remote_window.rs` (`ready_host`, :914, private).
  Choosing `RemoteAdapterLauncher` in `DebugHost::launcher` for a remote
  window needs a `pub(crate)` accessor there, so `remote_window.rs` in
  scope, or a follow-up card. C1 doesn't need it.
