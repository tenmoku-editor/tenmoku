---
task_uid: "01ma3r27smv15fedr1eqq9b7eh"
task: "T2569"
rev: 1
type: "feature"
complexity: "xs"
criteria:
  - id: "C1"
    text: "extensions/grammars/bibtex/test/sample.bib.golden captures author, title, journal and the other field names as property, and tocs/acm in field values as constant; the grammar golden check T2132 used passes"
    required: true
    manual: false
  - id: "C2"
    text: "fe-config test grammar_colour_distinction every_grammar_golden_tells_its_roles_apart passes unchanged"
    required: true
    manual: false
---

# BibTeX field names are drawn as keys (property) and @string macro references as constants, not in the plain text colour

## Problem

USER report 12-18 (screenshot of extensions/grammars/bibtex/test/sample.bib in Yohen): a BibTeX entry's
field names (`author`, `title`, `journal`, `year`) are drawn in the plain text colour. `highlights.scm`
keeps upstream's choice of `@variable.builtin` for `(field name: (identifier))`, and Yohen and Hakuji
(like several themes) give `variable.builtin` the text colour. The same goes for a field value that names
an `@string` macro (`journal = tocs`, `publisher = acm`): it is `@variable.parameter`, also plain. Its
definition (`@string{ tocs = ... }`) is `@constant`.

## Change

In `extensions/grammars/bibtex/highlights.scm`:
- `(field name: (identifier) @property)`: a field name is an entry's key, like Terraform's attribute keys
  (`extensions/grammars/terraform/highlights.scm:36`).
- `(token (identifier) @constant)`: a macro reference takes its definition's colour.
- Extend the header comment's list of changes from upstream with both, saying why.

Regenerate `test/sample.bib.golden` the way T2132 (428c91967) made it, and check the colour-distinction
audit (`crates/fe-config/tests/grammar_colour_distinction.rs`) still passes for the new golden. If it
reports a clash, fix it in the query, not with a new allow-list entry, unless there is no other way (then
say why in the allow entry, which needs the test file in scope: ask for a respec).
