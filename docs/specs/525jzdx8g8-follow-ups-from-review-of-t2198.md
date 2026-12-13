---
task_uid: "01m9rdaazkj25j7s525jzdx8g8"
task: "T2500"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2198

Findings of the review of T2198 that don't block the merge (below merge.block_severity):

- F4 low crates/fe-git/tests/tags.rs:12: The git_at/git helpers still duplicate crates/fe-workbench/src/tests/git_branch_menu.rs:37 and :65. Implementation notes now document a proposed follow-up, but the previously requested extraction remains unimplemented; sharing these affected runners does not require migrating every existing fe-git test.
  fix: Extract a configurable, date-controlled Git runner into fe-git test support and reuse it from the affected tests; leave unrelated test migrations for the documented follow-up.
  instances: crates/fe-git/tests/tags.rs:12, crates/fe-git/tests/tags.rs:44

## Implementation notes

- **F4.** `fe_git::testing::git_at` (`crates/fe-git/src/lib.rs`) is the dated
  runner, and `crates/fe-git/tests/tags.rs` and
  `crates/fe-workbench/src/tests/git_branch_menu.rs` use it in place of their
  own copies. Each keeps a `git` one-liner for its default date. The settings
  are the union of the two copies'; a `-c` leading `args` overrides them.
- **Hidden module, not a feature.** fe-git has no `test-support` feature, and
  adding one needs both crates' `Cargo.toml`, outside this card's scope. So
  the module is `#[doc(hidden)]` and always built, inline in `lib.rs`, which
  is in scope.
- **Left for the follow-up.** The other test runners in fe-git and the
  workbench, as T2198's notes describe, among them the undated ones at
  `crates/fe-git/src/lib.rs` (`tests::git`), `crates/fe-git/src/branch.rs`
  (`tests::git`) and `crates/fe-workbench/src/tests/mod.rs` (`git`).
