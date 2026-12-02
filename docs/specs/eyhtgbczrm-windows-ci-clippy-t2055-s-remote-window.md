---
task_uid: "01m8v9pcdzbmmmxjeyhtgbczrm"
task: "T2327"
rev: 3
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "GH CI windows Clippy passes on a draft PR from a ci/* branch (cite its run id), with Windows Test reached"
    required: true
    manual: false
  - id: "C2"
    text: "cargo clippy --workspace --all-targets -- -D warnings is clean on macOS, and no #[allow(dead_code)] is added for these items"
    required: true
    manual: false
---

# Windows CI Clippy: T2055's remote window helpers are dead code on Windows (remote_window.rs, workbench_root.rs, remote_pill.rs, tests/mod.rs active_path)

Main CI run 46850741364 (main 0bbf7d14c, T2055) fails the windows job at Clippy
(`-D warnings`, dead code). T2266 fixed T2060's share; these are T2055's remote
window helpers, which are used only from Unix-only callers:

- `crates/fe-workbench/src/remote_window.rs`: unused import at :41 (`Path`/`PathBuf`), `link_of` :493, `connect_remote` :510, `settle_file_window` :740, `open_file` :779, `folder_window_above` :806, `open_in` :830
- `crates/fe-workbench/src/workbench_root.rs:199` `set_remote_root`
- `crates/fe-workbench/src/remote_pill.rs:364` `said`, `link`, `menu_items`
- `crates/fe-workbench/src/tests/mod.rs:372` `active_path` (test build)

## Fix

Gate each with the same `cfg` as its callers (or move it into the cfg'd block
that uses it). Don't add blanket `allow(dead_code)`. If remote windows are meant
to work on Windows and a caller is wrongly Unix-only, say so in a block note
rather than widening the feature here. No Unix behaviour change.

## Scope and evidence

Clippy stops at the first crate that fails, so more Windows-only dead code may
show once these are gated. If it's in other files, block with the list and the
lead widens the scope. Prove it with a draft PR from a `ci/*` branch, as T2266
did, and cite its run id. Locally, `cargo clippy --workspace --all-targets
-- -D warnings` stays clean on macOS.

## Also: notebook.rs test helpers (main CI run 46879003579, main after T2266)

The same windows Clippy step also fails on `crates/fe-workbench/src/notebook.rs`
(from T1980, notebook cells II): `#[cfg(test)] fn kernel_of` (:2039) is never used
and `pub(crate) use tests_support::*;` (:2071) is an unused import on Windows,
because their only callers are Unix-only tests. Gate them to match their callers
(e.g. `#[cfg(all(test, unix))]`), with no `#[allow(dead_code)]`. notebook.rs is
added to the scope for this.

## Implementation notes

- Gated with the callers' `cfg`: `link_of`, `settle_file_window`, `open_file`,
  `folder_window_above`, `open_in`, `set_remote_root`, `active_path` and the
  `Path` import (`unix`); `connect_remote`, `RemotePill::{said, link,
  menu_items}` with the `said` field, and notebook.rs's `kernel_*`,
  `any_kernel` and `tests_support` (`all(test, unix)`). No Unix behaviour
  change from the gates, and no `allow(dead_code)`.
- `SAID` in `crates/fastedit/tests/location_handoff.rs`, whose users are
  `unix` and `linux` only, is gated `unix` (scope widened in revision 3).
- T2064 F6 fixed: one task polls `gone` before the opening work
  (`opens::serve`). Regression:
  `tests::a_request_cancelled_before_it_is_served_opens_nothing`, which fails
  on the old two-task code. It sits in `tests/mod.rs` because
  `tests/remote_open_shim.rs` is out of scope, and reuses
  `tests/remote_window.rs`'s `Served`, `app`, `window_on` and `draw`.
- T2064 F4 not consolidated, the shared homes being out of scope; for the lead
  to file as a follow-up (line numbers as the review gave them):
  - argument parsing: `tenmoku-server/src/shim.rs:546`, `:571` against
    `fastedit/src/cli.rs:260`, `:288`
  - wait and window lifecycle: `fe-workbench/src/remote_window.rs:1169`,
    `:1374` against `fastedit/src/wait.rs:99`, `fastedit/src/ipc.rs:1075`
  - session and PTY fixtures: `fe-workbench/src/tests/remote_open_shim.rs:137`,
    `tenmoku-server/tests/open_shim.rs:61`,
    `tenmoku-server/src/pty_tests.rs:41` against
    `fe-workbench/src/tests/remote_window.rs:177`,
    `tenmoku-server/tests/pty_service.rs:84`. The F6 test's bare mux pair
    belongs in that consolidation too (like `fe-remote-client`'s
    `remote/open.rs` test `connected`).
- C1: CI run 46973094220 (draft PR #34, head 9f2942264): windows Clippy passed
  and Test ran, 11906 of 11913 passing. The 7 that fail are outside this card,
  all in fe-workbench, for the lead to file:
  `plugin_host::plugin_language::plugin_language_tests::{plugin_definitions_inside_the_open_root,
  plugin_locations_by_an_alias_are_read_in_open_buffers,
  plugin_locations_read_in_open_buffers,
  plugin_locations_through_links_out_of_the_root_are_dropped}` ("empty answer
  from a server without a completion signal");
  `tests::remote_trust_not_local::a_remote_window_is_not_trusted_by_a_local_folders_decision`
  (`remote_trust_not_local.rs:19` unwraps a `Path` error);
  `workbench::recent_picker::recent_location_tests::{choosing_a_remote_folder_in_the_picker_opens_a_window_on_its_host,
  choosing_a_remote_folder_on_the_start_page_opens_a_window_on_its_host}`
  (no window opens: remote windows are unix only).
