---
task_uid: "01m8qqm4tdbne7b5w70eaakx9b"
task: "T498"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1900 (Mac T2249)

Findings of the review of T1900 that don't block the merge (below merge.block_severity):

- F1 medium extensions/grammars/prisma/grammar-source.toml:10: The pinned grammar cannot parse ordinary decimal defaults such as `rating Float @default(4.5)`: its number rule accepts only digits, and its member-expression rule cannot consume a decimal point after a number. The sample uses `Float @default(0)`, leaving this failure undetected. The spec explicitly requires blocking on ordinary Prisma parse failures.
  fix: Add a decimal-default regression case and capture its failing parse tree. Use a permitted newer upstream commit that fixes it, or block the card for the specified fork decision; do not silently patch the parser or host.
  instances: extensions/grammars/prisma/grammar-source.toml:10, extensions/grammars/prisma/test/sample.prisma:43

- F2 medium extensions/grammars/prisma/grammar-source.toml:10: The pinned grammar mishandles empty line comments. Its `developer_comment` rule is `seq('//', /[^/].*/)`; the generated lexer consumes a newline as the required character after `//`, then consumes the following line. Consequently, `//\nmodel User {\n  id Int @id\n}` loses its model declaration to the comment and produces parse errors. Bare `//` at EOF also cannot form a comment.
  fix: Add regression cases for an empty comment before code and at EOF, record the failing parse trees, and resolve through a qualifying upstream update or the spec's blocked-card/fork decision.
  instances: extensions/grammars/prisma/grammar-source.toml:10

- F3 low extensions/grammars/prisma/highlights.scm:100: The generic call-expression rule overrides the earlier column-type captures. With last-pattern precedence, `Unsupported` in `location Unsupported("circle")?` becomes `function`, despite the explicit `type.builtin` rule above. The upstream corpus confirms that these field types contain a call_expression, and the submitted sample does not exercise them.
  fix: Place the generic function capture before the column-type rules, or otherwise exclude field-type calls, and add an Unsupported field to the sample and golden.
  instances: extensions/grammars/prisma/highlights.scm:100

## Implementation notes

- F3: moved the generic `call_expression` `@function` pattern ahead of the
  `column_type` patterns in `extensions/grammars/prisma/highlights.scm` (last
  match wins) and added `location Unsupported("circle")?` to the sample; the
  golden now has `Unsupported` as `type.builtin`. No new component; reused the
  existing wasm golden test (`every_extension_highlights_its_sample`).
- F1, F2: per the Mac lead's ruling (a), neither forked nor re-pinned; the pin
  is already upstream `main`. Recorded as known limits in a
  comment in `extensions/grammars/prisma/grammar-source.toml` (a README is not an
  allowed extension file). Parse trees were not captured (no
  `tree-sitter` CLI available); the comment describes them from the review.
