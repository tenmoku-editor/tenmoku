; From tree-sitter-bibtex at 8d04ed27b3bc7929f14b7df9236797dab9f3fa66,
; https://github.com/latex-lsp/tree-sitter-bibtex, path queries/highlights.scm,
; licence MIT (the grammar's own, see LICENSE). Every capture is already in
; fe-syntax's vocabulary and the query uses no predicates. Changes from
; upstream:
; - Upstream captures the whole (command) node, whose extent covers a braced
;   argument, so the gaps between the words inside `\emph{a b c}` are coloured
;   as the command while the words themselves are strings. Capturing the
;   command's name alone leaves the argument to the patterns for its own nodes.
; - A field name is @property, not @variable.builtin: it is an entry's key, and
;   several themes draw @variable.builtin in the plain text colour.
; - A bare identifier in a value names an @string macro, so it is @constant like
;   its definition, not @variable.parameter, which is also drawn plain.

[
  (string_type)
  (preamble_type)
  (entry_type)
] @keyword

[
  (junk)
  (comment)
] @comment

[
  "="
  "#"
] @operator

(command
  name: (command_name) @function.builtin)

(number) @number

(field
  name: (identifier) @property)

(token
  (identifier) @constant)

[
  (brace_word)
  (quote_word)
] @string

[
  (key_brace)
  (key_paren)
] @attribute

(string
  name: (identifier) @constant)

[
  "{"
  "}"
  "("
  ")"
] @punctuation.bracket

"," @punctuation.delimiter
