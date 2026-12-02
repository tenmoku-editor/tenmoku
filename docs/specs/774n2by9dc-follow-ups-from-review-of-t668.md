---
task_uid: "01m8r5jzwq1sgwhe774n2by9dc"
task: "T789"
rev: 2
type: "chore"
complexity: "l"
criteria: []
---

# Follow-ups from review of T668

Findings of the review of T668 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-gpui/src/completion_menu/auto.rs:165: Automatic requests still perform an unbounded row copy on the UI thread. Both CompletionSession::new calls reach fe-editor's completion::word_start, which copies row_start..offset before searching backward. Consequently, typing a short word near the end of a huge plain-text row copies that entire row at each debounce pause, potentially twice when items arrive. The new bounded word_at helper and background word scan do not prevent this stall.
  fix: Change the shared session word-start lookup to read backward in bounded chunks without copying the preceding row, and add coverage exercising session creation through the automatic completion path on a long row.
  instances: crates/fe-gpui/src/completion_menu/auto.rs:165, crates/fe-gpui/src/completion_menu.rs:325, crates/fe-gpui/src/completion_menu.rs:373
