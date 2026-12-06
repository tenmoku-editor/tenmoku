---
task_uid: "01m954px36pb9t0q41yry6d8td"
task: "T833"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "No private settings-store helper remains in the four files; each calls crate::tests::settings_file"
    required: true
    manual: false
  - id: "C2"
    text: "Every test in chat_tool_loop_tests, chat_panel_tests, chat_picker_tests and tests::git_auto_fetch passes unchanged in behaviour"
    required: true
    manual: false
---

# fe-workbench tests share one settings-store helper: chat_tool_loop, chat_panel, chat_picker and git_auto_fetch tests use tests::settings_file instead of private copies (follow-up of T1792) (Mac T2379)

Follow-up of T1792 (landed ac724fd). T1792 lifted one shared settings-store test helper into
`crates/fe-workbench/src/tests/mod.rs:519` (`pub(crate) fn settings_file(dir, text, cx)`), but left
four private copies doing the same job (AGENTS.md: reuse, don't copy):

- crates/fe-workbench/src/chat_tool_loop_tests.rs:196 `settings(dir, text, cx) -> BatchSender`
- crates/fe-workbench/src/chat_panel_tests.rs:308 `settings(dir, text, cx) -> (PathBuf, BatchSender)`
- crates/fe-workbench/src/chat_picker_tests.rs:66 `settings(dir, text, cx) -> BatchSender`
- crates/fe-workbench/src/tests/git_auto_fetch.rs:128 `settings(dir, text, cx) -> (PathBuf, BatchSender)`

## The fix

Delete the four copies and call `crate::tests::settings_file` from each (dropping the path where a
caller doesn't need it). If a copy differs in a way a caller relies on, extend `settings_file` with a
parameter rather than keeping the copy. No behaviour change: every test in the four files passes as
before.
