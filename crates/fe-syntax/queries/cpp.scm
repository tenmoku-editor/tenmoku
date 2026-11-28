; Ours. After the C and C++ crates' queries, so these win on the same node.
; C++ layers on C's crate query, not on queries/c.scm.
;
; Every operator token is an `operator`: C's crate query captures only some,
; and C++'s none. The conditional's `?` and `:` are operators only there;
; other `:`, `...` and `::` keep their highlights. `~` is an operator only in
; an expression, not a destructor's name.
[
  "!" "%" "%=" "&=" "*=" "/" "/=" "<<" "<<=" "<=" ">=" ">>" ">>=" "^" "^="
  "|" "|=" "<=>" "->*" ".*"
  "and" "or" "not" "xor" "bitand" "bitor" "compl" "not_eq" "and_eq" "or_eq"
  "xor_eq"
] @operator
(unary_expression "~" @operator)
(conditional_expression ["?" ":"] @operator)

; A template's `<` and `>` bracket its arguments or parameters; C's bare
; operator list would paint them.
(template_argument_list
  "<" @punctuation.bracket
  ">" @punctuation.bracket)
(template_parameter_list
  "<" @punctuation.bracket
  ">" @punctuation.bracket)
