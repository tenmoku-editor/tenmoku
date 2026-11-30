---
task_uid: "01m8pjnfrs3c3ez9rn2grwn987"
task: "T492"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1465 (Mac T2081)

Findings of the review of T1465 that don't block the merge (below merge.block_severity):

- F1 medium extensions/grammars/starlark/highlights.scm:35: The field predicate uses Vim-style negative assertion syntax, but fe-syntax evaluates #match? using Rust regex. Here @! matches literal characters, so no valid attribute identifier matches. Ordinary fields such as ctx.label.name consequently remain variables instead of properties; the golden records this error.
  fix: Replace the predicate with a supported equivalent, such as #not-match? against ^[A-Z], and regenerate the golden to verify ordinary fields become properties while method calls retain their method highlighting.
  instances: extensions/grammars/starlark/highlights.scm:35

- F2 medium extensions/grammars/starlark/highlights.scm:260: With later patterns winning, the generic function.call pattern overrides every identifier-based function.builtin match. The golden confirms that fail, len, enumerate and range all lose their builtin classification. Removing priority properties without preserving their effect through ordering leaves the builtin rule ineffective.
  fix: Order generic call patterns before specialized builtin patterns, preserving constructor and method precedence, then regenerate and inspect the golden.
  instances: extensions/grammars/starlark/highlights.scm:85, extensions/grammars/starlark/highlights.scm:260, extensions/grammars/starlark/test/sample.bzl.golden:73, extensions/grammars/starlark/test/sample.bzl.golden:78, extensions/grammars/starlark/test/sample.bzl.golden:85, extensions/grammars/starlark/test/sample.bzl.golden:89, extensions/grammars/starlark/test/sample.bzl.golden:153, extensions/grammars/starlark/test/sample.bzl.golden:283, extensions/grammars/starlark/test/sample.bzl.golden:305
