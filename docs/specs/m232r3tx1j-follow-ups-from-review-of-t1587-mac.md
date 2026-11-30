---
task_uid: "01m8n631m986cynrm232r3tx1j"
task: "T491"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1587 (Mac T2235)

Findings of the review of T1587 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/problems_detail.rs:245: Diagnostic matching ignores code and source, then takes the first match. When two diagnostics share a range, severity and message but have different codes or sources, selecting the second sends the first diagnostic to the server. The pane can consequently offer and apply the wrong diagnostic's fix.
  fix: Match the selected diagnostic's code and source as well, or preserve its identity through selection. Add a regression test with colliding diagnostics and verify the request and applied fix for each selection.
  instances: crates/fe-workbench/src/problems_detail.rs:245

- F2 medium crates/fe-workbench/src/problems_detail.rs:208: The disk-text cache is keyed only by path and never invalidated. After viewing a closed file's snippet, opening, editing, saving and closing that file reuses its original text. Updated file diagnostics likewise cannot refresh this cache, so current diagnostic ranges can underline obsolete content.
  fix: Invalidate cached text when the file is opened or its contents/diagnostics change, preferably sharing the existing unopened-file cache and its lifecycle. Test the closed-to-open-to-saved-to-closed transition and refreshed file diagnostics.
  instances: crates/fe-workbench/src/problems_detail.rs:208

- F3 medium crates/fe-workbench/src/problems_detail.rs:264: The lookup discards every candidate except the first before checking whether its edit can be previewed. If that candidate is command-only or edits only another file, the pane shows no fix even when a subsequent preferred quick fix supplies a valid edit for this buffer.
  fix: Keep candidates in preference order and select the first supported, successfully resolved action with a previewable buffer edit. Add coverage where an unsupported candidate precedes an eligible preferred fix.
  instances: crates/fe-workbench/src/problems_detail.rs:264, crates/fe-workbench/src/problems_detail.rs:771
