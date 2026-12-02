---
task_uid: "01m8s7cj367bk5ncrvr3kea1k1"
task: "T790"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T676

Findings of the review of T676 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/build_runner.rs:345: Diagnostic paths retain `..` components. Rustc can report these for modules loaded through `#[path]`, such as `src/../shared.rs`. Problems integration and editor lookup compare paths directly, so this becomes a separate file from an already-open `shared.rs`; clicking the problem can open another tab instead of using its existing buffer. Task-tab diagnostics already normalize these paths.
  fix: Normalize every resolved diagnostic path consistently with task-tab diagnostics before storing SourceProblem values. Add coverage that reports a path containing `..` and verifies grouping and navigation reuse the existing file.
  instances: crates/fe-workbench/src/build_runner.rs:342, crates/fe-workbench/src/build_runner.rs:345, crates/fe-workbench/src/build_runner.rs:349

- F2 low crates/fe-workbench/src/build_runner.rs:506: Build refusal paths reuse test-specific messages: with no folder, Build Project says “Open a folder to run its tests”; after an unsuccessful save, all_saved says “Save your changes to run the tests.” Both describe the wrong command.
  fix: Add build-specific catalogue messages for these cases, or parameterize the shared helpers so builds receive appropriate text; cover both refusal paths.
  instances: crates/fe-workbench/src/build_runner.rs:506, crates/fe-workbench/src/build_runner.rs:521

## Implementation notes

- F1: `message_path` now runs its result through `task_problems::normalize` (made `pub(crate)`, a one-word visibility change in task_problems.rs, reused, not copied).
- F2: new `workbench-build-runs-no-folder` / `-not-saved` messages. `Workbench::build_saved` (build_runner.rs) repeats the four-line unsaved check of `Workbench::all_saved` (test_commands.rs:198) because that file is outside scope; the shared home would be an `all_saved` taking its message, for the lead to follow up.
