---
task_uid: "01m9qs1dza3pvne7frn2jqt9h2"
task: "T2498"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2195

Findings of the review of T2195 that don't block the merge (below merge.block_severity):

- F1 low crates/fe-workbench/src/tests/title_bar_icons.rs:63: The new draw helper duplicates the reusable crate::tests::draw at crates/fe-workbench/src/tests/mod.rs:300. It already differs by omitting the final executor drain, creating another independently maintained rendering helper contrary to AGENTS.md's reuse requirement.
  fix: Import crate::tests::draw and remove the local helper; this requires no modification to tests/mod.rs.
  instances: crates/fe-workbench/src/tests/title_bar_icons.rs:63
