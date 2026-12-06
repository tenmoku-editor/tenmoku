---
task_uid: "01m934ch2rvq9hb56xr7tb970w"
task: "T825"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T737

Findings of the review of T737 that don't block the merge (below merge.block_severity):

- F1 medium extensions/grammars/groovy/highlights.scm:286: The predicate only excludes operators followed by whitespace, so an implicit-return multiplication such as `x *x` still captures the left operand as a function. Whitespace after a binary operator is optional, leaving the reported arithmetic-highlighting defect for a common formatting variant.
  fix: Handle multiplication regardless of whitespace after `*`, while preserving genuine juxtaposed calls, and add golden cases for both spacing variants and actual calls.
  instances: extensions/grammars/groovy/highlights.scm:286, extensions/grammars/groovy/highlights.scm:292

## Implementation notes

- F1: both `juxt_function_call` predicates in
  `extensions/grammars/groovy/highlights.scm` now reject any argument starting
  with `*` (so `*` and `**`, however spaced), and `+`/`-` only when whitespace
  follows, so `println -x` stays a call.
- `x -1` and `x +1` still highlight `x` as a function: they are spelled the same
  as a call with a signed argument, which the query can't tell apart.
- Golden cases added to the existing `test/sample.groovy`; checked with
  `scripts/build-grammar-wasm.sh groovy`.
