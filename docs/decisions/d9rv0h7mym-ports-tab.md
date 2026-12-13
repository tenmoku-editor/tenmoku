# The Ports tab and the pill's forward count (T2067, remote 10c)

Design § 6 and § 4 (docs/designs/remote-development.md), D § 8
(docs/decisions/j8wvgszah0-remote-development.md).

## What was built

- `crates/fe-workbench/src/ports_panel.rs`: `PortsPanel`, the Ports tool
  window, over kiln-ui's `List` (rows, selection, keys, a11y), with
  `EmptyState`, `IconButton` row actions, `Button` and `TextField` for
  Forward a Port…. `PortRow` / `PortSource` are the rows' plain data, so
  the panel builds on every platform; the data behind them is unix's.
- The rows come from the window's `RemoteLink::port_rows`: the link's
  `Forwards` (each forward's local port, the port asked for, Settings or
  Added), refined by `RemotePorts::rows` with the host's last report
  (process and pid), where each port came from (Settings, then Added by the
  user, then Task if a running configuration declares it, else Detected),
  and the heard ports that aren't forwarded (dimmed, `text.faint`).
- Forward a Port… parses with `fe_config::remote_settings::PortForward`
  (the `remote.ports` reader), so `3000` and `3000:13000` mean what they
  mean in settings. It forwards through `RemotePorts::add`, so the toast's
  ledger knows of it (no later offer for it, no run's end stops it) and a
  failure shows the existing "Couldn't forward port" toast.
- Stop Forwarding goes through `RemotePorts::stop_forwarding`: it drops the
  ledger's want (an in-flight forward stops as it lands, as for a run's
  end) and marks the port offered, so it isn't offered again while it
  listens.
- The pill's count is the link's forwards, read live in `pill_state` as the
  round trip is; `RemotePorts` notifies on each change and the link
  re-notifies, so the pill and every Ports tab redraw.
- The tab joins the bottom panel in `attach_remote`, so a local window has
  none. Forwarded Ports runs `Workbench::show_ports`.

## Choices

- **No rail-foot button, and the tab doesn't move.** Design § 4 says only
  that the bottom panel gains a Ports tab. Adding it to `BOTTOM_TOOLS` would
  have put it on every window's rail foot and moved the six rail-foot test
  pins (T1571 notes), and moving it needs workbench_chrome.rs, out of
  scope. `Place::default_of` names it bottom; `movable` still refuses it.
- **Focus without workbench_chrome.rs.** `Workbench::bottom_tool_focus`
  falls back to `Dock::plugin_panel_focus` for ids it doesn't know; that
  now answers the Ports tab's focus too (`Dock::set_ports_focus`), so focus
  checks (`bottom_panel_focused`, focusing the bottom panel) see it.
- **Source `Task "dev"`.** (Review r1 F5, rev 5.) `Workbench::declare_ports`
  takes the task's label or launch configuration's name; `RemotePorts`
  keeps each run's name, and a declared forward's Source names the latest
  run declaring it.
- **DataTable not used.** kiln-ui's `DataTable` has no per-row actions or
  dimmed rows, and kiln-ui is out of scope; the tab has a handful of rows,
  so a `List` with fixed column widths lines up with its header.
- **Screenshots:** `show_remote_ports` (doc-hidden, like
  `show_remote_state`) gives the scene its rows without a connection.

## Scope gap (resolved in rev 4)

`crates/fe-workbench/src/tests/remote_pill.rs` (`each_state_has_its_menu`)
asserted `!PillAction::ForwardedPorts(2).enabled()` ("The Ports tab is phase
10's"). The lead added the file to scope in rev 4 and the assertion now says
the item is enabled. `PillAction::enabled` is now true for every item; it
stays because the menu and that test still call it.

## Review r1 (rev 5)

- F1: `RemotePorts::declare` and `release` notify, so the pill count and
  Source follow a run starting and ending.
- F2: the tab has its own focus handle on its root (header and rows), which
  hands focus to the rows; the dock's focus checks see the field as the
  bottom panel's.
- F3: with no connection, Forward a Port… keeps its field and says "Not
  connected to <host>"; a row's Forward says so too.
- F4: `ports_panel` (with the `vim` flag) is in the dock-leave bindings in
  fastedit.toml; the field sits in `text_input`, so those keys don't apply
  while typing.
