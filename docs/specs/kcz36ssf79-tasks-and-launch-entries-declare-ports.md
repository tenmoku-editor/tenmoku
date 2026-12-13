---
task_uid: "01m9nhy0d8e8kw38kcz36ssf79"
task: "T2491"
rev: 8
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A ports key on a .tenmoku/tasks.toml or .tenmoku/launch.toml entry parses in the remote.ports forms, and a bad entry is reported like the file's other bad keys (task_defs_tests.rs and a launch_defs test)"
    required: true
    manual: false
  - id: "C2"
    text: "Starting such a task or run in a remote window forwards its declared port when it appears, with remote.auto_forward off (crates/fe-workbench/src/tests/remote_declared_ports.rs)"
    required: true
    manual: false
  - id: "C3"
    text: "The user docs describe the ports key"
    required: true
    manual: false
  - id: "C4"
    text: "mod remote_ports in crates/fe-workbench/src/lib.rs carries no dead_code allow (cfg(any(unix, test)) instead)"
    required: true
    manual: false
---

# Tasks and launch entries declare ports = [...] in the remote.ports forms, forwarded when they appear in a remote window (T2066 C3 follow-up)

# Tasks and launch entries declare the ports they listen on (remote 10b, C3)

T2066's C3 ("ports a run or task configuration declares are forwarded when they appear") had no field to read: `task_defs::Task` has none, and `launch_defs`' `port` is a debugger attach target. Lead decision 12-12 (docs/decisions/jmj5zrawq1-detected-ports.md, "Open questions" 1): add a `ports` key to `.tenmoku/tasks.toml` entries and `.tenmoku/launch.toml` entries, in the `remote.ports` forms (`ports = [5173, "5432:15432"]`), parsed in task_defs.rs and launch_defs.rs with the same parser `remote.ports` uses. When such a task or run starts in a remote window, call that window's `RemotePorts::declare` for each, so the port is forwarded when it appears whatever `remote.auto_forward` says. In a local window the key does nothing. A bad entry is reported like the file's other bad keys.

## Carried from T2490 (lead, 12-13)

In `crates/fe-workbench/src/lib.rs` (about line 150-154), replace the `cfg_attr(not(test), allow(dead_code))` on `mod remote_ports;` with `#[cfg(any(unix, test))] mod remote_ports;`. T2490's worker checked that `cargo check` builds with no warnings that way.

## Respec (lead, 12-13 ~04:3xZ)

- Added to scope: debug_session.rs, launch_defs/detect.rs, and the files whose Task/LaunchConfig struct literals the new `ports` field breaks (listed in scope). Touch those only to fill the new field.
- `remote_window.rs` is NOT added yet: T2476 holds it (a live claim, so the respec would be rejected). Do everything else first: C1, C3, C4, and C2's parts outside remote_window.rs. Then block once more with "ready for remote_window.rs", and the lead adds it once T2476 lands. Keep the remote_window.rs change to what C2 needs (declaring on a window's RemotePorts, and the forwarder taking a local port for "5432:15432").
- run_consent: ports do NOT join run_consent's subjects. Forwarding only happens while the consented run is live, and it binds loopback only. Note this under Known limits.

## Implementation notes

C4 is done. C1 to C3 need files outside the scope (checked 12-12):

- `crates/fe-workbench/src/remote_window.rs`: a link's `Ports::detected` is
  private there, so nothing else can reach a window's `RemotePorts` to declare
  on it. Its forwarder also takes only the host port (`remote_window.rs`,
  `make_ports`), so `"5432:15432"` can't ask for its local port.
- `crates/fe-workbench/src/debug_session.rs`: `start_config` is where every
  launch configuration starts; `run_widget.rs` only dispatches `debug.start`.
- A `ports` field on `Task` and `LaunchConfig` breaks their struct literals in
  `task_commands.rs`, `debug_session.rs`, `debug_test.rs`,
  `test_runnables.rs`, `launch_defs/detect.rs`, `task_run_tests.rs`,
  `task_problems_panel_tests.rs`, `test_commands_tests.rs` and
  `tests/{operations,terminal_b3,remote_pty_window,runs_panel,runs_model,debug_session,debug_attach,run_consent,launch_defs}.rs`
  (all under `crates/fe-workbench/src/`). `tests/launch_defs.rs` is also where
  C1's launch_defs test belongs.

For the lead to decide: `run_consent`'s subjects don't include `ports`, so a
project could change them without asking again, and with `"host:local"` it
picks the local port this machine listens on.

C2: `Workbench::declare_ports` (`task_run.rs`) is called as a task starts and
as a launch configuration passes its consent gate (`debug_session.rs`
`start_config`), and tells the window's `RemotePorts` through
`RemoteLink::declare_ports`. The forwarder now takes the local port too, which
changes two lines of `tests/remote_port_toast.rs` (its stand-in forwarder and
its `declare` call).

A declaration lasts as long as its run (review round 1, F1).
`RemotePorts::declare` returns a `gpui::Subscription` the run holds: a task's
tab drops it when the session exits, closes or reruns, and the debugger when
nothing is starting or running. Dropping the last one for a port stops the
forward made for it, not one from `remote.ports`, the toast or
`auto_forward = "forward"`. `free_port` moved to `tests/mod.rs` (F3).

Reused: `PortForward::from_toml` (`fe-config`, shared with `remote.ports`'
validation, F2) and the `config-remote-ports-not-array` message.

Late completions (review round 2, F1): `Ledger` in `remote_ports.rs` numbers
each want of a port and keeps one forward in flight per port. A completion for
a replaced want stops what it made and makes the newer one, unless it made it
at the same local port. F4: `RemotePorts::configure` records every
`remote.ports` entry, bound or not, so no run's end stops one.

## Known limits

- `ports` are not part of `run_consent`'s subjects (lead, 12-13): changing them
  doesn't ask for consent again. Forwarding only happens while the consented run
  is live, and it binds loopback only.
