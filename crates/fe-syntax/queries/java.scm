; Ours. After the crate's query, so this wins on the same node.
; A name that labels a value is a property; a call's name stays a method.
(field_access field: (identifier) @property)
(field_declaration declarator: (variable_declarator name: (identifier) @property))
(element_value_pair key: (identifier) @property)

; Every operator token is an `operator`: the crate's query captures only
; `@`. `<` and `>` are operators only in a binary expression (generics stay
; uncaptured), and `?` and `:` only in a ternary (a wildcard's `?` keeps its
; highlight). `->` in lambdas and switch rules counts; `::`, `...` and `@`
; keep their highlights.
[
  "!" "!=" "%" "%=" "&" "&&" "&=" "*" "*=" "+" "++" "+=" "-" "--" "-=" "->"
  "/" "/=" "<<" "<<=" "<=" "=" "==" ">=" ">>" ">>=" ">>>" ">>>=" "^" "^="
  "|" "|=" "||" "~"
] @operator
(binary_expression ["<" ">"] @operator)
(ternary_expression ["?" ":"] @operator)
