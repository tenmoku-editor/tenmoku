---
task_uid: "01m8fr6tkwgmkmw6aqgz1bv3e1"
task: "T766"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T625

Findings of the review of T625 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-chat/src/conversation.rs:1128: The status comparison removes the documented fallback for providers that omit ToolInputParsed. A finished last call containing cut-short raw JSON as a string at max_tokens now triggers an invalid-input resend and potentially fails, instead of keeping finished text and ending Done. Both the new provider contract and this function's comment promise the previous string fallback.
  fix: When input_status is None, retain the input.is_string() fallback; explicit NonObject must override it. Add coverage for cut-short input without a status.
  instances: crates/fe-chat/src/conversation.rs:1128

- F2 medium crates/fe-chat/tests/tool_input_parse_status.rs:44: The regression constructs a parsed string without emitting ToolInputParsed::NonObject. It therefore passes because all strings without status are now treated as complete, masking F1, and never exercises the explicit NonObject status central to this change. No provider test verifies that parsed strings and malformed JSON produce distinct statuses.
  fix: Emit NonObject before BlockFinished in the regression, and add decoder coverage verifying NonObject versus Unparsed and their ordering before BlockFinished.
  instances: crates/fe-chat/tests/tool_input_parse_status.rs:44

## Implementation notes

- F1: `Turn::ended_mid_input` takes an explicit status first (only `Unparsed`
  was cut short); without one, a string input was cut short, as
  `ChatEvent::ToolInputParsed` documents.
- F2: the regression now sends `NonObject` before `BlockFinished`, and a new
  case covers cut-short input without a status. Decoder tests sit in
  `fe-chat-anthropic/src/events.rs`, the in-scope file.
- Reused the test file's `reply_with_call` helper (now taking an optional
  status) and factored its cut-short checks into
  `assert_keeps_finished_text_only`.
