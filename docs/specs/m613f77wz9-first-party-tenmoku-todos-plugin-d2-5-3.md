---
task_uid: "01m71szzhkvc8a51m613f77wz9"
task: "T1714"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "extensions/plugins/todos builds as a plugin and uses a panel, a job over the workspace, settings and navigation.open."
    required: true
    manual: false
  - id: "C2"
    text: "Tests in crates/fe-workbench/tests/first_party_todos.rs: `first_party_todos_scans_a_fixture_workspace`, `first_party_todos_panel_lists_and_opens`, `first_party_todos_respects_job_cancel`."
    required: true
    manual: false
  - id: "C3"
    text: "Declares only the capabilities it needs."
    required: true
    manual: false
---

# First-party tenmoku.todos plugin (D2, 5.3)

# First-party tenmoku.todos plugin (D2, 5.3)

Draft id D2 of the plugins stage 3 plan (docs/decisions/dqsjfernkt-plugins-stage-3.md, section 6). The design is approved by the user (2026-11-09); questions Q1 to Q7 follow the design's proposals.

Section 5.3. D1 is a dependency only to serialise first_party_* test conventions; reuse D1's harness.

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

- **Shape.** The interactive instance reads no file. One job at a time (`scan`)
  walks the preopened roots in a worker store, shows its progress in the panel
  itself (`set-view` while nothing is listed, else a `patch` of the bar) and
  returns what it found. A `buffer-saved` file is scanned alone, in a job too,
  while the panel shows or once it next does.
- **Capabilities.** `panels`, `jobs` and `fs.read:workspace`. No `commands`
  (Refresh and Cancel are panel buttons) and no `buffer.read` (paths of saves
  come with the event).
- **Reused.** The `extensions/plugins/blocks` layout (build script, manifest,
  `tests/logic.rs` declared from the workspace's test); `serde_json` and
  `wit-bindgen` as locked there, `wasip2` for the preopens, which std has no
  call for. `todo_comments::Keywords` is compared with the default keywords by
  a test, so the lists can't drift apart.
- **To share, outside this scope.**
  - The `first_party_*` test harness. D1 (T1713) isn't landed, so its harness
    doesn't exist; `serially`, `api`, `App`, `click_rail`, `press`, `draw`,
    `until` and `until_view` in `crates/fe-workbench/tests/first_party_todos.rs`
    follow `crates/fe-workbench/tests/first_party_blocks.rs`, whose items are
    private to that binary. A shared support module for both is a follow-up.
  - The keyword rule of `crates/fe-workbench/src/todo_comments.rs`
    (`scan_source`) is written again in `extensions/plugins/todos/src/todos_core.rs`
    (`scan_line`): a guest can't depend on fe-workbench (gpui), and the source
    is private to it.
- **Not listed in the index.** There is no `registry.toml`:
  `scripts/build-plugin-registry.sh` archives the manifest, the module,
  `LICENSE*` and `README*`, not the schema file `[contributes.plugin] settings`
  names, so a listed plugin with settings would fail to load once installed.
  A follow-up for the script, then this and any other plugin with settings.
- **Measured.** At the caps (10,000 items, 2,502 files) `job-finished`, its
  `set-view` included, takes 11 ms of its 100 ms in a debug host.
- **Checked by hand.** With a guest that ignores `job-context.cancelled`,
  `first_party_todos_respects_job_cancel` fails: 2.05 s to stop.
