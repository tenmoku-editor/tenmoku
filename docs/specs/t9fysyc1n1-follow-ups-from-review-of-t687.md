---
task_uid: "01m8v63sm1bv3j4mt9fysyc1n1"
task: "T797"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T687

Findings of the review of T687 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/close_many.rs:86: A pending Close Folder request only considers the panes and tab IDs captured when it began. For example, while a dirty-close prompt is pending in another window, this request can be queued; tabs or panes opened in this window before it commits are excluded from confirmation and removal, yet the root is still closed. The window can consequently retain old-folder tabs instead of showing the Start page.
  fix: Re-evaluate all current panes and tabs for a folder close before committing, including confirmation of newly opened dirty tabs, or abort and restart the close when its scope changes. Add a regression test for a queued close with a new tab or pane.
  instances: crates/fe-workbench/src/close_many.rs:86, crates/fe-workbench/src/close_many.rs:93

- F2 medium crates/fe-workbench/src/close_many.rs:93: The root-change guard runs only after the captured tabs have been removed. If a queued or pending close is followed by opening another folder, committing the old request still closes those tabs even though the new root is retained, contrary to the intended cancellation of the entire operation when the root changes.
  fix: Validate that the original root is still current before removing any tabs, and abort the whole transaction if it changed; add a regression test for a root change while the request waits.
  instances: crates/fe-workbench/src/close_many.rs:93, crates/fe-workbench/src/close_many.rs:53
