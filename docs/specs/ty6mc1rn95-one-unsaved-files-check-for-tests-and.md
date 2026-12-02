---
task_uid: "01m8w0r0ysbnyzyjty6mc1rn95"
task: "T798"
rev: 1
type: "refactor"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Workbench::build_saved is gone; build_runner.rs and all_saved share one unsaved-editor check in test_commands.rs that takes the toast message"
    required: true
    manual: false
  - id: "C2"
    text: "{\"stage\":\"vet\"}"
    required: true
    manual: false
  - id: "C3"
    text: "{\"stage\":\"test\"}"
    required: true
    manual: false
---

# One unsaved-files check for tests and builds: build_saved reuses all_saved with the build's message (follow-up of T790)

# One unsaved-files check for tests and builds

T790's implementation notes (review of T676, F2) left this for the lead: `Workbench::build_saved`
(crates/fe-workbench/src/build_runner.rs:595) repeats the unsaved-editor check of
`Workbench::all_saved` (crates/fe-workbench/src/test_commands.rs:198) line for line, differing only in
the toast's text, because test_commands.rs was outside T790's scope.

Factor the check into one helper in test_commands.rs that takes the toast message, for example
`all_saved_or(&self, message: String, cx)`. `all_saved` calls it with `not_saved()` and keeps its
callers (debug_test.rs, test_runner.rs, test_commands.rs) unchanged. Delete `build_saved` and call the
helper with `tr!("workbench-build-runs-not-saved")` from build_runner.rs.

No behaviour change: the existing tests in crates/fe-workbench/src/tests/build_runner.rs (the build
refusal after an unsuccessful save) and the test runner's unsaved-file tests must pass unchanged.

## Implementation notes

Extended the existing unsaved-editor check: `Workbench::all_saved`
(crates/fe-workbench/src/test_commands.rs) now calls `all_saved_or`, which
takes the toast message. `Workbench::build_saved` is deleted and
build_runner.rs calls `all_saved_or`. This resolves T790 F2 and T787 F17.
