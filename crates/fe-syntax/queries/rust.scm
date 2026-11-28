; Ours. After the crate's query, so these win on the same node. A field name
; written as a key in a struct expression or pattern is a `property`: a key
; written in code labels a value; data files keep `string.special.key`.
; Shorthand fields, field declarations and field access keep their
; highlights.

(field_initializer
  field: (field_identifier) @property)

(field_pattern
  name: (field_identifier) @property)

; Every operator token is an `operator`: the crate's query captures only `*`,
; `&` and `'`. `=>`, `->`, `?` (try and `?Sized`), `..` (ranges, struct
; bases, rest patterns) and `@` bindings count, as Python's `->` and
; JavaScript's `=>` do.
[
  "!=" "%" "%=" "&&" "&=" "*=" "+" "+=" "-" "-=" "->" ".." "..." "..="
  "/=" "<<" "<<=" "<=" "=" "==" "=>" ">=" ">>" ">>=" "?" "@" "^" "^="
  "|=" "||"
] @operator

; `/` and `!` are in doc-comment markers too, `<` and `>` in generics, `|` in
; closures, and `!` in a macro call, the never type and inner attributes:
; these are operators only in expressions, patterns and token trees. The
; grammar doesn't parse a token tree (macro arguments, attributes), so any of
; these in one is an operator; strings there keep `string`.
(binary_expression ["/" "<" ">" "|"] @operator)
(unary_expression "!" @operator)
(or_pattern "|" @operator)
(token_tree ["/" "!" "<" ">" "|"] @operator)
(token_tree_pattern ["/" "!" "<" ">" "|"] @operator)
(token_repetition ["/" "!" "<" ">" "|"] @operator)
(token_repetition_pattern ["/" "!" "<" ">" "|"] @operator)

; A closure's parameter pipes bracket its parameters.
(closure_parameters "|" @punctuation.bracket)
