; Ours. Go's query has earlier patterns win, so this file goes before the
; crate's, and in it the exception before the rule.
;
; A key in a composite literal is an expression. In a struct literal it's a
; field name, a `property` (a key written in code labels a value; data files
; keep `string.special.key`); in a map, slice or array
; literal it's a value, a variable or constant. The type-elided inner literals
; of `[]Book{{Title: x}}` have no type, and count as structs. A named map type
; (`type M map[string]int; M{k: 1}`) reads as a struct too: the grammar can't
; tell it apart.

(composite_literal
  type: [(map_type) (slice_type) (array_type) (implicit_length_array_type)]
  body: (literal_value
    (keyed_element
      key: (literal_element (identifier) @variable))))

(keyed_element
  key: (literal_element (identifier) @property))

; Every operator token is an `operator`: the crate's query lists all but
; bit clear, `&^` and `&^=`.
["&^" "&^="] @operator
