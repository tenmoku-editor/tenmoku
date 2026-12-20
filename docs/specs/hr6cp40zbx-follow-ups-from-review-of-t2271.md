---
task_uid: "01ma7a0zy1g5g64shr6cp40zbx"
task: "T2621"
rev: 2
type: "chore"
complexity: "xs"
criteria: []
---

# Follow-ups from review of T2271

Findings of the review of T2271 that don't block the merge (below merge.block_severity):

- F2 low crates/fe-syntax/tests/file_mappings.rs:28: The lock and registered helpers copy the JSON-Wasm stand-in fixture setup in crates/fe-syntax/tests/m_file_sniff.rs:111 and :118. Calling this pattern reused in Implementation notes does not satisfy AGENTS.md's requirement to factor shared test helpers.
  fix: Extract the shared lock and stand-in registration setup into fe-syntax test support and use it from both test files, parameterizing cleanup where needed.
  instances: crates/fe-syntax/tests/file_mappings.rs:17, crates/fe-syntax/tests/file_mappings.rs:28


Lead note: the shared helper already exists in `crates/fe-syntax/tests/support/mod.rs` (T2380): `lock`, `registered(withdrawn, languages)`, `manifest_dir`, `grammar_file`. Use it (`mod support;`) from file_mappings.rs, m_file_sniff.rs (:111, :118) and m_file_sniff_lexing.rs (:79), and drop their local copies. Don't add a new helper. A file that doesn't use every helper puts `#[allow(dead_code, reason = "...")]` on its `mod support;` line.

## Implementation notes

Reused `crates/fe-syntax/tests/support/mod.rs` (`lock`, `registered`,
`manifest_dir` through them, and `grammar_file` in `file_mappings.rs`) in
`file_mappings.rs`, `m_file_sniff.rs` and `m_file_sniff_lexing.rs`, and
dropped their local copies. No new helper.
