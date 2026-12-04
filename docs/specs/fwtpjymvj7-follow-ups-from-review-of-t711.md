---
task_uid: "01m91pvc9zr6knjafwtpjymvj7"
task: "T819"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T711

Findings of the review of T711 that don't block the merge (below merge.block_severity):

- F5 medium crates/fe-structural/src/rewrite.rs:213: Preserving literal template lines changes the target indentation of a multiline capture on a later template line to that line's whitespace, rather than the match start line's indentation required by the spec. For example, with an eight-space match indent and a four-space template line, the capture's subsequent lines are shifted four spaces too far left, which can alter or break indentation-sensitive code.
  fix: Preserve literal text while computing the capture's target indentation from the match start line, and test a multiline capture on a later template line whose indentation differs from the match's.
  instances: crates/fe-structural/src/rewrite.rs:202, crates/fe-structural/src/rewrite.rs:213, crates/fe-structural/src/rewrite.rs:226

## Implementation notes

- F5: `Rewrite::expand` takes a multiline capture's target indent from the
  match's start line only; template text stays literal. This also covers
  whitespace the template writes before a capture on its first line, which
  used to add to the target when the match opened its line.
- Reused the existing `leading_whitespace`, `line_start` and
  `push_indented` helpers and the `rewritten` test helper.
