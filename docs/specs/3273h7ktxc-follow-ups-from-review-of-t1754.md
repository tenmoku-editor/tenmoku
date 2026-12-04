---
task_uid: "01m8dt0kf6gfq3fy3273h7ktxc"
task: "T2177"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1754

Findings of the review of T1754 that don't block the merge (below merge.block_severity):

- F13 medium crates/fe-workbench/src/project_panel_undo.rs:543: Moved-entry preflight checks the destination before recognizing a missing source. After renaming a.txt to b.txt, deleting b.txt and recreating a.txt makes Undo retain the permanently unundoable entry as a retryable conflict. This blocks surviving members of the operation and older history indefinitely. An unreachable old path similarly masks a missing source.
  fix: Classify a missing current source as Gone before checking destination conflicts or accessibility. Add undo/redo regression tests combining a missing source with an occupied or inaccessible destination, including a multi-entry operation whose remaining members should proceed.
  instances: crates/fe-workbench/src/project_panel_undo.rs:543

## Implementation notes

- F13: the moved-entry preflight (`ProjectPanel::members`) now classifies a
  missing current source as gone, through the existing `what` closure, before
  it looks at the old path.
- Tests in `tests/project_undo.rs` reuse its helpers (`project`, `open`,
  `select`, `writable`, `depth`, `toasts`); they cover undo and redo with the
  destination taken or unreachable.
