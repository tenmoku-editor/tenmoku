---
task_uid: "01m7x6ezxbb8r8mt003jbfnfs2"
task: "T2055"
rev: 6
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "`tenmoku ssh://host/path`, an IPC handoff of one, a remote recent and a remote window at reopen open a window whose HostSet is a RemoteHost on one shared connection per host; a file URI opens in its folder's window or a new one rooted at its directory (design § 1)"
    required: true
    manual: false
  - id: "C2"
    text: "The pill sits left of project ▾ and shows each of design § 4's seven states with its tooltip, menu and accessible name; crates/fe-workbench/src/tests/remote_pill.rs drives a fake connection through every state"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-workbench/src/tests/remote_window.rs over an in-process server: the tree lists and a host-side change reloads a clean buffer. Tab open and save through the window FsHost, with the stale-stamp prompt, is a separate card that depends on this one."
    required: true
    manual: false
  - id: "C4"
    text: "remote.dev_server is read from user settings for the connect; Show Log shows the connection log"
    required: true
    manual: false
  - id: "C5"
    text: "A screenshot golden of the title bar with the pill in Connected and Reconnecting states, made on macOS"
    required: true
    manual: false
---

# Open a remote folder: ssh:// locations from the CLI, IPC, recents and reopen open a window on a RemoteHost, with the remote pill and its seven states in the title bar (remote 5a)

# The remote window and pill (remote 5a)

D § 6 (window identity, reopen in Connecting), § 11 (connect states), § 2.5 (heartbeat RTT in the tooltip). Design § 1 (ways in), § 4 (title, the pill table, status bar slot), § 3 (first connect seen from the pill: Installing with a progress underline).
The connect dialog is card 5b, the async tab/tree states card 5c, AI hiding card 5d. Reconnect behaviour beyond showing the states is T1991.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

**Shape**

- `remote_window.rs` keeps one `RemoteLink` per host while a window is on it (the `Links` global):
  - It holds the connection (`fe_remote_client::Conn`), the pill's state and the connection log.
  - A window's `HostSet` is the link's from the start: `pending::PendingHost` over a slot that becomes the `RemoteHost`.
  - Files, watch and search wait for the first connect, since their traits run them off the UI thread.
  - A pty or process start never waits, because a terminal opens on the UI thread.
  - A failed or cancelled connect fails all of these at once.
  - The link connects once its first window joins (`attach_remote`), with ssh's prompts in that window.
  - It disconnects when its last window goes.
- **The connect** (`ssh_dialer`):
  - `SshTransport`, which uses `ssh://user@host:port` when a port is given;
  - the window's git prompts (`git_askpass::prompter`) as the connector's `SignIn`, so sign-ins show the existing CredentialPrompt and the connector reports `SigningIn`; `signing_in` adds Connecting once answered;
  - `ServerSource::for_build` with `remote.dev_server` from user settings, or the release `Download` into `<cache>/remote-server`.

  Tests swap the dialer through `set_dialer`.
- **Ways in:**
  - `cli.rs`: `Cli::remote_locations` and `report_remote`, which now reports only `ssh://` text that doesn't parse.
  - `ipc.rs`: `route` calls `open_remote`.
  - `recent_picker.rs`: confirm, Open in New Window and the start page.
  - `reopen.rs`: remote windows count toward the restore limit in order.

  All of them go through `open_remote`:
  - A location some window already has brings that window up.
  - Otherwise the app's opener (`set_remote_window_opener`, main.rs `open_remote_window`) opens a window.
  - A file location opens in the window on the nearest folder above it on that host, or in a new window on its directory. If the host is connected this is decided before any window opens; if not, once the host answers, and the provisional window closes.
- **main.rs:**
  - A remote window's settings are the user's only (`settings_root`).
  - Its layouts are kept under its `ssh://` text, which is the same digest as `LayoutStore::at`.
  - A launch with only remote targets opens the first as its first window.
- **The tree** opens its root through the window's FsHost (`FileTree::open_on`, called from `ProjectPanel::start`). Case-insensitivity is probed through the host with a case-swapped stat that compares dev/ino, in place of `fpathconf`, so a remote root never touches this machine's disk.

**Reused**

- kiln-ui `PopupMenu`, which is the pill's menu (`take_focus`, `item_nodes`, `disabled`).
- kiln-ui `Button`: ghost, icon, name and tooltip.
- `Tooltip`, `fe_ui::announce`, and the title bar's `DRAWN`/`LAST_TOOLTIP` test hooks.
- `git_askpass::askpass`, `Workbench::notify`, and `recent_picker::queue`.
- `loader::read_on`, used by the reload test.
- `fe_project::LocalTreeFs` behind the test server.
- The screenshots' `Settle` path: `capture_with` now builds through `capture_built`, which the remote scene shares.

**Copies the lead may want shared** (their shared home is outside this card)

- Show Log's read-only tab, `remote_window.rs` `show_log`, repeats `plugin_log.rs:232-242` (`new_editor`, `set_read_only`, `set_tab_title`, `add_item`, focus). A `Pane::open_read_only(text, title, icon_by)` would serve both. It belongs in pane.rs, which T2260 has.
- The pill's menu anchoring (deferred + anchored under recorded bounds) follows `project_panel_new_menu.rs:330-350` and the branch menu's.

**Limits and follow-ups**

- kiln-ui has no broken-link icon, so Disconnected shows `CircleX`.
- `State::SigningIn` maps to Needs sign-in, and the real connect reports it, since the window's prompt is the connector's own askpass answer. Sign In brings the prompting window forward.
- RTT comes from `mux.rtt()` when shown. Forwarded Ports is disabled until phase 10's Ports tab exists.
- Reconnecting is only shown. A lost link goes to Disconnected, and Reconnect dials again; T1991 owns resuming.
- `FileTree::apply` (watcher batches) still stats on this machine. A remote tree's watcher updates need fe-project's apply through the host, which is 5c or T2260's.
- Tab open and save are T2260's. The reload test opens its tab from `loader::read_on` over the window's FsHost.
- `recent_picker::cant_open_remote` keeps its name because `start_page.rs` (out of scope) calls it. It now opens the folder.
- A remote window's root isn't recorded as a local recent (`workbench.rs`); `record_location` records its `ssh://` location.
- The window title and project ▾ read `title_bar::window_name`: `app — neon` remote, the folder's name local.
- On Linux, where no unified title bar is drawn, the pill sits in the menu bar's row: kiln-shell `window_frame::set_top_row_leading`, a per-window item, because `shell.rs` (which builds `TopRow`) is out of scope.
- `tenmoku --wait` refuses a remote target (exit 2) until T2260 opens remote tabs; its message is in fe-workbench's catalogue, since `crates/fastedit/l10n` is out of scope.
- A window opened on a location that proved a file, and kept for a tab opened in it meanwhile, is re-rooted at the file's folder (`Workbench::set_remote_root`); `re_root` takes a `ProjectLocation`.
- `FileTree::open_on` asks this machine's case rule for a root it shares, else probes inside the root (`host_ignores_case`).
- Reused: `runs_panel::progress_line`, `kiln_shell::close`, `title_bar::location_name`, `git_askpass`'s prompt. `tests::active_path` (tests/mod.rs) is the shared copy of a helper also private in `ai_changes_panel_tests.rs:828`, `chat_apply_tests.rs:185`, `closed_editors_tests.rs:107`, `save_as_tests.rs:449`, `project_panel_filter_tests.rs:363`, `project_panel_nav_tests.rs:109`, `tests/quick_open_races.rs:79` and `tests/project_new_menu.rs:116`, all outside this card: a follow-up could point them at it.
- Review r1's F2, F3 and the live connect log moved to T1991, and F4 to T2260: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Open Folder inside a remote window still re-roots it (`set_root`) with the remote hosts. Recents open a local folder in a new window instead; Open Folder is the connect dialog's card (5b).
