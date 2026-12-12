---
task_uid: "01m9gmx23000e85mgdf1xx4qks"
task: "T2475"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-syntax test indent_branch_in_error: in Verse, Enter after an else and after an else if with no body yet, inside an if nested two deep, indents the new row one level past the inner if's row"
    required: true
    manual: false
  - id: "C2"
    text: "Existing indent tests for every grammar pass unchanged (cargo nextest run -p fe-syntax)"
    required: true
    manual: false
  - id: "C3"
    text: "The same test: in Verse, comment contents never count as an intervening if: an else after an if whose body ends in an indented comment, or with a comment row (line or block) between them, lines up with its own if, top level and nested (T2265 review F5)"
    required: true
    manual: false
---

# Indent queries can name the row an incomplete else/else if lines up with inside an ERROR parse, so a nested if's branch indents right in Verse (T2265 F2)

## Problem (T2265 review round 2, F2)

In Verse (and likely other grammars), an `else` / `else if` typed with no body yet, inside a NESTED `if`, parses as one flat ERROR node that starts above the inner `if`. `closer_outdents` in `crates/fe-syntax/src/indent.rs` only answers with an ancestor's start row, so no `indents.scm` query can name the row the branch should line up with: Enter after such an `else` indents relative to the wrong row. Top-level incomplete `else` already works (T2265).

## Change

Give indent queries a way to mark the row a branch keyword lines up with when the parse is an ERROR (e.g. a capture or predicate naming the matching opener's row inside the ERROR, found by scanning back for the unclosed `if` at the branch's nesting depth), used by `closer_outdents`. Verse's `indents.scm` then uses it for nested incomplete `else`/`else if`. Keep the existing behaviour for every grammar that doesn't use the new capture.

## Implementation notes

- Two captures in `indent.rs`: `@_indent.follows_opener` on a branch and
  `@_indent.opener` on what it may follow. `closer_outdents` answers with the
  row of the last opener before the branch that's indented no more than it,
  and None when that's the branch's own column; `suggest_indent` goes a level
  in from it for the row after a branch with no body (the row ends in the
  branch or in `:`). The `_` names make 0.4.0-preview.6, which loads
  extension indents queries and rejects unknown captures, ignore them.
- The opener search reuses `Compiled::wide_error` (the query without the
  patterns over an error's children) and `Predicate::holds`.
- Verse marks every `else`, not only one in an error: the blank row Enter
  adds can change the parse from an error to a clean tree.
- The Verse tests in `tests/indent_branch_in_error.rs` are `#[ignore]`d, as
  `verse_indents.rs` is (the gate has no wasi-sdk). The JSON fixture test
  covers the captures in the gate. Both use `tests/support`.
- Limits: `else if (B)` with no `:` isn't treated as a header (a `then:` may
  follow). A one-line `if … else …` before the branch, at its column or less,
  still counts as an opener.
- Follow-up outside this scope: `extensions/grammars/README.md` doesn't
  list the two captures.
