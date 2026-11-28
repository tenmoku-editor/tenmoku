; Ours. After the crate's query, so this wins on the same node. A field named
; in a designated initializer, `.x = 1`, is a `property`: a key written in code labels a value; data files keep
; `string.special.key`.
; Field declarations and field access keep their highlights.

(initializer_pair
  designator: (field_designator (field_identifier) @property))

; Every operator token is an `operator`: the crate's query captures only
; some. The conditional's `?` and `:` are operators only there; other `:`,
; `...` and `::` keep their highlights.
[
  "!" "%" "%=" "&=" "*=" "/" "/=" "<<" "<<=" "<=" ">=" ">>" ">>=" "^" "^="
  "|" "|=" "~"
] @operator
(conditional_expression ["?" ":"] @operator)
