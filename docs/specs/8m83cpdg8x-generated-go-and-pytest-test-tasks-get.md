---
task_uid: "01m9xg2zsf340aps8m83cpdg8x"
task: "T2515"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "ResolvedTest::task() gives Go and pytest tests a task_defs::Source other than File (a new variant for editor-resolved tests, named in source_name), and run_consent.rs is unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "A test in tests/run_consent.rs declines a tasks.toml task, then runs the identical Go test task from test_command() in the same root: it runs with no prompt, both while the file entry exists and after it is removed"
    required: true
    manual: false
  - id: "C3"
    text: "a_task_made_by_the_editor_is_not_taken_for_a_files builds its task with the new variant, and the Go test pin in test_commands_tests.rs asserts it"
    required: true
    manual: false
---

# Generated Go and pytest test tasks get their own task source, so a tasks.toml entry with the same label and command never lends them its run consent (T2251 review F2)

Finding of the review of T2251 below merge.block_severity:

- F2 medium crates/fe-workbench/src/run_consent.rs:253: content matching still substitutes for provenance. test_runnables.rs:459-460 gives generated Go and pytest tasks Source::File. task_subject (run_consent.rs:252) then matches them by label, command, cwd and env against READ (run_consent.rs:201), which never forgets an entry. So declining a tasks.toml task also blocks an identical generated test, even after the file entry is removed.
  fix: give editor-resolved tests their own task_defs::Source variant, so task_subject's existing `source != File` check excludes them. Don't touch run_consent.rs (T2253 reserves it). Use test_command()/ResolvedTest::task() in the regression so it compiles at base.

## Implementation notes

- New `task_defs::Source::Editor` for tasks resolved from a runnable (Go, pytest); `run_consent.rs` is unchanged, its `source != File` checks exclude it.
- Reused the run_consent test helpers (`project`, `build`, `run_task`, `started`, `answer`) and `task_commands::project_files`.
