---
task_uid: "01m8jnvmq2qz3t7kpmv4nvb0p2"
task: "T776"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T636

Findings of the review of T636 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-syntax/queries/java-injections.scm:38: Both text-block patterns validate individual multiline_string_fragment nodes instead of the complete string. Java's grammar separates escapes into sibling nodes, so a text block containing \\d+ still injects the backslash-free fragment d+, contrary to the required limit. Backslash-free blocks containing quotes can also have multiple fragments, which these patterns parse separately instead of as one regex.
  fix: Check the entire enclosing text block for backslashes and inject its complete content as one regex layer. Add regression tests for escaped text blocks staying strings and backslash-free blocks whose regex syntax spans multiple fragments.
  instances: crates/fe-syntax/queries/java-injections.scm:38, crates/fe-syntax/queries/java-injections.scm:48

## Implementation notes

- F1: the two text-block patterns in `java-injections.scm` now capture the whole literal for the backslash
  check, match once per literal (anchored on its first piece) and set `injection.combined`, so all of a
  block's pieces are one regex layer. No engine change: this is the existing combined injection.
- A call such as `Pattern.matches(..)` still matches both patterns, as before; the two injections cover the
  same ranges, so the engine keeps one layer for them (`layer()` in `src/injection.rs`).
- Tests in `tests/regex_injections_csharp_java.rs` use the public `Syntax::injected_nodes`. The escaped and
  quoted text-block tests fail on the old query.
- Reuse: that file's `spans`/`has` helpers were extended to `highlighted` and `layers`. They are now copies,
  to be shared in a test support module (outside this task's scope): `highlighted`, `spans` and `has` at
  `crates/fe-syntax/tests/regex_injections.rs:16,34,42` and
  `crates/fe-syntax/tests/regex_injections_csharp_java.rs:12,37,52`; the layer-root filter at
  `regex_injections.rs:121` and `regex_injections_csharp_java.rs:42`.
