---
task_uid: "01m8fn9948ae6jcsrgcbqcny4s"
task: "T765"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T622

Findings of the review of T622 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-chat-view/src/tool_rows.rs:1069: New-file and emptied-file previews bypass TextDiff's size guard and allocate every row before retaining only 40. A 10 MiB newline-heavy file requires hundreds of MiB of temporary row storage synchronously in set_tool_row, potentially freezing or exhausting memory in the UI.
  fix: Apply a size bound before the empty-side branch, or scan those inputs incrementally while retaining only PREVIEW_ROWS and counting the remainder. Add coverage for large additions and deletions.
  instances: crates/fe-chat-view/src/tool_rows.rs:1069

- F2 low crates/fe-chat-view/src/tool_rows.rs:1064: When both texts are empty, this branch selects Added and text_rows("") returns one empty row. An unchanged empty file therefore displays a green '+' row implying a content change; creating an empty file also incorrectly shows an added content line.
  fix: Return an empty row list when both sides are empty, retaining the path header if needed, and test unchanged empty files and empty-file creation.
  instances: crates/fe-chat-view/src/tool_rows.rs:1064

## Implementation notes

- F1: both fixes the finding offers. `preview_rows` returns `None` ("Too large
  to preview") when either side is over `fe_editor::text_diff::MAX_DIFF_BYTES`,
  new and emptied files included, so no single row copied into a preview is
  longer than that. Under the limit, rows are split lazily and `cut_rows` keeps
  the first `PREVIEW_ROWS`, counting the rest without storing them, for
  one-sided previews and diffs alike.
- F2: both sides empty gives an empty row list; the path header still shows.
- Reused `MAX_DIFF_BYTES` and `TextDiff` from fe-editor, and the existing
  `Chat` test harness (added an `edit_row` fixture beside `run_row`).
- Possible follow-up (outside this scope): the `\r\n`/`\r`/`\n` row splitting in
  `crates/fe-chat-view/src/tool_rows.rs` (`all_rows`, there before this task)
  does the job of `split_rows` in `crates/fe-editor/src/inline_diff.rs:166`,
  which is private and returns a `Vec`. fe-editor could expose one lazy
  splitter for both.
