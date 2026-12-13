---
task_uid: "01m7x6fdht4znrrsd9rv0h7mym"
task: "T2067"
rev: 6
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A remote window's bottom panel has a Ports tab with design § 6's columns (Port, Local address with \"5173 was in use\", Process, Source), dimmed detected rows, row actions and the empty state; a local window has no Ports tab (crates/fe-workbench/src/tests/ports_panel.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "Forward a Port… takes `3000` or `3000:13000`; the pill shows `neon · 2` and its Forwarded Ports item opens the tab"
    required: true
    manual: false
  - id: "C3"
    text: "Screenshot goldens of the Ports tab with rows and empty, made on macOS"
    required: true
    manual: false
---

# The Ports tab in remote windows' bottom panel and the pill's forward count (remote 10c)

# Ports tab (remote 10c)

Design § 6 (Ports tab, the pill count), § 4 (pill menu), § 10 (drawing needed). D § 8.
The bottom-panel tool window touch points and rail-foot pins are listed in the Runs panel notes (T1571): expect test pins on the bottom panel's tab list.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- New `crates/fe-workbench/src/ports_panel.rs` (`PortsPanel`, `PortRow`, `PortSource`), added to the bottom panel in `attach_remote`; tests in `src/tests/ports_panel.rs`; goldens `ports_tab_rows` / `ports_tab_empty` (bottom band of the window). Design notes and choices: `docs/decisions/d9rv0h7mym-ports-tab.md`.
- **Reused:** kiln-ui `List`/`ListRow` (rows, selection, a11y), `EmptyState`, `IconButton`, `Button`, `TextField`; `fe_config::remote_settings::PortForward` for parsing `3000` / `3000:13000` (the `remote.ports` reader); `RemotePorts`' ledger and its "Couldn't forward port" toast for Forward a Port… (`RemotePorts::add`) and Stop Forwarding (`RemotePorts::stop_forwarding`); `Dock::plugin_panel_focus` as the focus seam the workbench already falls back to. kiln-ui `DataTable` was not used: it has no per-row actions or dimmed rows, and kiln-ui is out of scope.
- **Review r1 (rev 5):** Source shows `Task "<label>"` (the label comes through `Workbench::declare_ports`); `ports_panel` joined the dock-leave bindings in fastedit.toml.
- **Scope gap (resolved, rev 4):** `src/tests/remote_pill.rs` asserted Forwarded Ports was disabled; the lead added it to scope and the assertion now says it's enabled.
