---
task_uid: "01ma07kj1t7mghbkp3pxvshn6f"
task: "T2542"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1712

Findings of the review of T1712 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-workbench/src/plugin_bridge.rs:763: A multiline open waiting behind a Save As loses its selection. Pane::open_once_saved resumes by calling open_tab, which increments open_serial even though this is the same request. Consequently, extend treats the resumed open as superseded and stops, leaving only the initial caret instead of the requested range.
  fix: Preserve request identity across the Save As continuation while still rejecting genuinely superseding opens. Add a bridge regression test opening a multiline range in an existing file whose path is reserved by a pending Save As.
  instances: crates/fe-workbench/src/plugin_bridge.rs:763
