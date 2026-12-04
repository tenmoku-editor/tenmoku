---
task_uid: "01m9186gyyrd3qevgypyxwf6yq"
task: "T818"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T710

Findings of the review of T710 that don't block the merge (below merge.block_severity):

- F4 medium crates/fe-structural/src/matcher.rs:309: An omitted synthetic suffix makes the matcher accept every remaining child, including real syntax. For example, the Rust pattern `let $X = 1` can match `let x = 1 else { return; };` because `open_end` ignores the `else` clause as well as the semicolon. This produces false structural matches.
  fix: Retain enough information about the omitted suffix to allow only the corresponding source syntax, rather than accepting arbitrary remaining children, and test a let-else declaration.
  instances: crates/fe-structural/src/matcher.rs:309, crates/fe-structural/src/multi.rs:302

- F5 medium crates/fe-structural/src/multi.rs:359: The last multi wildcard is forced to consume all remaining children even when the pattern has an open end. For `let $X = $$$VALUE` against `let x = 1;`, the capture includes the semicolon, so a constraint such as `$VALUE: text=1` rejects an otherwise valid match.
  fix: Account for an omitted suffix when choosing the last multi wildcard's run, and test both its captured range and a constraint on that range.
  instances: crates/fe-structural/src/multi.rs:359

## Implementation notes

- `PatternNode::open_end` became `PatternNode::omitted`: the suffix-only
  children the compile dropped. After the pattern's children a file node may
  have those (compared by kind, in order, any absent) and nothing else (F4).
- A list's last multi wildcard stops before the trailing nodes that are that
  suffix (F5).
- Reused `matcher::same_kind`; both matching paths share the new
  `matcher::is_suffix`.
