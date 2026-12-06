---
task_uid: "01m94r7mx4a716hsftwrgjmbke"
task: "T829"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "The 1,200-file tree only checks the scan; first_party_todos_panel_lists_and_opens clicks and opens on the small project, under the real 100 ms deadline"
    required: true
    manual: false
  - id: "C2"
    text: "20 consecutive runs of the first_party_todos binary pass under parallel fe-workbench load, with no plugin Stopped(Timeout)"
    required: true
    manual: false
---

# Flaky test: fe-workbench first_party_todos first_party_todos_panel_lists_and_opens: TODOs is unloaded at its 100 ms call deadline while navigation.open waits on a test thread drawing the 1,203-file panel (Mac T2360)

Flaky test: `fe-workbench::first_party_todos first_party_todos_panel_lists_and_opens` (crates/fe-workbench/tests/first_party_todos.rs) failed in GitHub CI Linux run 47020059733 (main after T2352) after 76.9 s. It panicked at first_party_todos.rs:314:9 with `timed out waiting for the other place in it`, which comes from the 60 s `until` after the second double click (on `TODO: write it`). In run 47013310210 it passed in 8.9 s. T1714 landed it just before.

Cause: the 60 s wait is not too tight. The plugin was gone. The `plugin_states` dump in the panic shows `tenmoku.todos` `Stopped(PluginDiagnostic { reason: Timeout, message: "a call ran past its 100ms deadline" })`, so the host unloaded it and nothing could open the place. The test runs the plugin "under the host's real limits": kiln-plugin limits.rs `CALL_DEADLINE` = 100 ms of wall time per call (runner.rs `guarded`, where a call that returns late has overrun too). The deadline also counts the call's imports. Activating a row calls `navigation::open` (todos src/lib.rs `activate`). fe-workbench plugin_bridge.rs `Editors` serves both `trusted_roots` and `open` by handing a job to the main thread and waiting (`Buffers::on_main`, `Handoff` up to the call's deadline). In a `#[gpui::test]` the main thread is the test thread. Between and after clicks it spends its time in `draw` (two `window.draw`s per `click`/`opened`). On top of that, this test alone holds a 1,203-file tree in the panel: 1,205 rows, re-flattened in plugin_panel.rs on each view, and the plugin re-sends that whole view on every activation. On a debug build and a loaded runner (the failing run was about 2-3x slower overall), a plugin hand-off can sit behind a draw for more than 100 ms. The plugin is then unloaded for a stall that isn't its own. The scan test and the refresh test click on the small `project` tree and pass.

Fix (test-only, first_party_todos.rs): keep the real 100 ms deadline, which the file's doc and first_party_blocks.rs rely on. Don't click or open anything while the panel holds the big tree. Split the test:
- One test keeps the 1,200-file tree and checks only the scan: status `4804 TODOs in 1203 files.`, 1,203 rows, files only until expanded.
- `first_party_todos_panel_lists_and_opens` keeps its name and does everything else on `project` alone: expand, double-click opens with the keyword selected, the second item in the same file, the keyboard path to notes.txt, and the gone-file note. Adjust the expected row counts to the small tree.

If repeated loaded runs still show `Timeout`, also make the test's `until` loops between clicks cheaper. Don't raise the deadline, and don't add a public limits hook to fe-workbench.

Out of scope, flagged for the lead: in the app, too, a main-thread stall of more than 100 ms while a plugin waits in `navigation.open`, `trusted_roots` or the buffer imports unloads the plugin with a Timeout. That is the documented limits.rs policy ("bounds a call's wasm and its other imports"), not changed here.

No regression test (test-only fix). Prove it with repeated runs: 20 consecutive `cargo nextest run -p fe-workbench --test first_party_todos` runs pass on a Linux host while a parallel `cargo nextest run -p fe-workbench` loads it, with no plugin left `Stopped(Timeout)`.


Helium lead note: helium T813 (a375c71c6, also on Mac main as ded280114) already raised the deadline for this file: `PREVIEW` sets `[extensions.plugin_limits."tenmoku.todos"] call_deadline_ms = 1000`. This card supersedes T813. Remove that override so the test runs at the real 100 ms deadline, as above.

## Implementation notes

- Removed the `call_deadline_ms = 1000` override (T813); the file runs at the real 100 ms deadline.
- The 1,200-file tree moved to `first_party_todos_scans_a_big_tree_to_its_files` (scan only, no clicks). `first_party_todos_panel_lists_and_opens` now runs on `project` (3 files, 5 rows once `src/main.rs` is expanded).
- Reused the file's existing `app`, `project`, `until_view` and `rows` helpers; nothing new was added.
- Validation: 20 consecutive `cargo nextest run -p fe-workbench --test first_party_todos` runs, each 10/10 passed, while a looping `cargo nextest run -p fe-workbench --no-fail-fast` ran throughout (confirmed alive after each of the 20 runs). No `Timeout` in any of the 20 logs. The earlier attempt's load run had stopped early on fail-fast; this one did not.
