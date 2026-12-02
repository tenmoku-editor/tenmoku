# T2055 (remote 5a): files the card needs outside its scope

Written 2026-12-01 by the T2055 worker, before any code, to ask for a
respec. The card's rule is "if a file outside it is needed, stop and
respec". Each item below names the file, the line that forces it, and the
criterion it blocks.

## C1: the ways in still say "can't open" outside the scope

Phase 1f left a "can't open a remote folder" stub at each way in. Those
stubs, and the tests that pin them, are in files the card doesn't list.

| Way in | Out-of-scope file | What it does today |
|---|---|---|
| CLI | `crates/fastedit/src/cli.rs:49-68`, `:153-164` | `Target::remote_error` asks `fe_workbench::hosts_for`, which is `Err(RemoteUnsupported)` for every remote location. `report_remote` prints "remote folders aren't supported yet" on the launch's stderr from inside `ipc::start`, before main.rs gets the targets. `Cli::plan` drops remote targets. |
| IPC handoff | `crates/fastedit/src/ipc.rs:965-1023` | `route` calls `cant_open_remote` for every remote target, and opens nothing when a request holds only remote targets. main.rs could strip remote targets from the handoff before `wait::serve`, but then `route` keeps a second, contradictory remote path. |
| Recents | `crates/fe-workbench/src/recent_picker.rs:207-217`, `:333`, `:455-461` | `cant_open_remote` shows the toast. The picker's confirm and Open in New Window both call it. `start_page.rs:82` calls it too, so changing its body in recent_picker.rs covers the start page. |

These tests assert the old behaviour and would have to change with it:

- `crates/fastedit/tests/location_handoff.rs`:
  - `a_launch_plan_leaves_a_remote_folder_out`
  - `the_app_says_on_stderr_it_cant_reopen_a_remote_window`
  - `a_launch_with_only_a_remote_window_to_reopen_opens_one_with_no_folder`
  - `a_launch_says_on_stderr_it_cant_open_a_remote_folder`
  - `a_handed_off_remote_folder_opens_nothing`
  - `a_remote_only_new_window_handoff_opens_no_window`
  - `a_terminal_launch_says_on_its_stderr_it_cant_open_a_remote_folder`
- `crates/fe-workbench/src/recent_location_tests.rs`:
  - `choosing_a_remote_folder_in_the_picker_says_it_cant_be_opened`
  - `choosing_a_remote_folder_on_the_start_page_says_it_cant_be_opened`

`fe_workbench::hosts_for` (workbench.rs) can stay synchronous and
local-only. A remote window's hosts come from remote_window.rs, after or
while it connects. Once cli.rs stops calling `hosts_for` for remote targets,
neither workbench.rs nor `tests/host_set.rs` (which asserts
`hosts_for(remote).is_err()`) needs to change.

## C3 (and C1's "a file URI opens in its folder's window"): tabs don't use the window's FsHost

- **Open:** `Pane::open` → `open_tab` reads with `loader::open(path)` on
  this machine (`crates/fe-workbench/src/pane.rs:1397-1403`), not through
  `Workbench::hosts.fs`. `loader::read_on(&dyn FsHost, …)` exists, but
  only workspace_edit.rs uses it.
- **Save:** `SaveJob::run_with` commits through a hard-coded `LocalFs`
  (`crates/fe-editor/src/disk.rs:174`). fe-gpui `pane_item.rs` runs the
  job, and nothing passes it a host.

The tree (`ProjectPanel::with_hosts`), the watch (`project_panel.rs:538`)
and disk sync (`disk_sync.rs`, through `FsHost`) do follow the window's
hosts. So "the tree lists" and "a host-side change reloads a clean buffer"
can run over a RemoteHost. "A file opens and saves" and "a stale-stamp save
shows the Overwrite / Cancel prompt" can't. Over an in-process server
serving this machine's files, the local reads and writes would reach the
same files, so a test would pass without ever going through the remote.
A reviewer would rightly call that a false pass.

T2057 (5c) depends on this card. It has `pane_item.rs` and `loader.rs` in
scope, but not `pane.rs` or `fe-editor/src/disk.rs`.

## Options for the respec

1. **Widen T2055.** Add the C1 files: cli.rs, ipc.rs, `tests/location_handoff.rs`
   in fastedit; recent_picker.rs and `recent_location_tests.rs` in
   fe-workbench. Also add the C3 files: `fe-workbench/src/pane.rs`,
   `fe-editor/src/disk.rs` (SaveJob through a `&dyn FsHost`, keeping
   `LocalFs` for its existing callers and tests) and
   `fe-gpui/src/pane_item.rs` (where the window's FsHost reaches the save).
2. **Recommended: split the tab I/O out.** Widen T2055 by the C1 files only.
   File a card ("tabs open and save through the window's FsHost", the
   phase 1a gap) with pane.rs, fe-editor `disk.rs` and fe-gpui
   `pane_item.rs`. T2055's C3 then depends on that card. Or keep the tree
   and reload parts here and move "a file opens and saves" and the
   stale-stamp prompt to that card. The SaveJob change touches fe-editor's
   save-conflict tests and every save path, so it needs its own review.
