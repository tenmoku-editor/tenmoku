; Ours, for TypeScript and TSX. After the crates' queries and javascript.scm,
; so these win on the same node.
;
; A type parameter list's `<` and `>` bracket it, as the crate's query has a
; type argument list's; JavaScript's bare operator list would paint them.
(type_parameters
  "<" @punctuation.bracket
  ">" @punctuation.bracket)

; Every operator token is an `operator`: a conditional type's `?` and `:`
; are the ternary's at the type level, and a tuple type's rest `...` is
; spread and rest's.
(conditional_type ["?" ":"] @operator)
(rest_type "..." @operator)
