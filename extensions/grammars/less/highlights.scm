;; From tree-sitter-less at commit e5ae6245f841b5778c79ac93b28fa4f56b679c5d,
;; https://github.com/jimliang/tree-sitter-less, path queries/highlights.scm
;; (MIT, see LICENSE), and mdovale/tree-sitter-less at commit
;; 02988c765d30adb0476657b5d220e8dfde1c07d3, path queries/highlights.scm (MIT,
;; the same copyright holders, see LICENSE), with the tree-sitter-css 0.25.0
;; queries/highlights.scm (MIT, see LICENSE-CSS) that the grammar extends
;; inlined ahead of them, so that a later pattern wins
;; (earlier_patterns_win = false). Changes: the CSS --custom-property pattern
;; moves after (property_name) @property so that it wins, and (plain_value)
;; @string goes ahead of its --custom-value pattern for the same reason; the
;; @spell capture is dropped, and so is the catch-all (arguments (variable))
;; @variable.parameter, an argument being a value; mixin parameters, names,
;; guards, interpolation, @import options, $prop, @@var, merge and rest
;; tokens are captured as Less patterns of our own.

(comment) @comment

(tag_name) @tag
(nesting_selector) @tag
(universal_selector) @tag

"~" @operator
">" @operator
"+" @operator
"-" @operator
"*" @operator
"/" @operator
"=" @operator
"^=" @operator
"|=" @operator
"~=" @operator
"$=" @operator
"*=" @operator

"and" @operator
"or" @operator
"not" @operator
"only" @operator

(attribute_selector (plain_value) @string)

(plain_value) @string

((plain_value) @variable
 (#match? @variable "^--"))

(class_name) @property
(id_name) @property
(namespace_name) @property
(property_name) @property
(feature_name) @property

((property_name) @variable
 (#match? @variable "^--"))

(pseudo_element_selector (tag_name) @attribute)
(pseudo_class_selector (class_name) @attribute)
(attribute_name) @attribute

(function_name) @function

"@media" @keyword
"@import" @keyword
"@charset" @keyword
"@namespace" @keyword
"@supports" @keyword
"@keyframes" @keyword
(at_keyword) @keyword
(to) @keyword
(from) @keyword
(important) @keyword

(string_value) @string
(color_value) @string.special

(integer_value) @number
(float_value) @number
(unit) @type

[
  "#"
  ","
  "."
  ":"
  "::"
  ";"
] @punctuation.delimiter

[
  "{"
  ")"
  "("
  "}"
] @punctuation.bracket

;; Less, the general identifier patterns first so that the later, more
;; specific ones win.

(js_comment) @comment

[
  "=="
  "!="
  "<"
  ">"
  "<="
  ">="
] @operator

(keyword_query) @function

(identifier) @variable

(variable) @variable

; A part of an interpolated name keeps the colour of the name.
(tag_name (identifier) @tag)
(class_name (identifier) @property)
(property_name (identifier) @property)

; @name: value declares a variable.
((property_name) @variable
 (#match? @variable "^@"))

"@plugin" @keyword

; @import's options: (reference), (css, optional).
(import_statement
  (parenthesized_value (plain_value) @keyword))
(import_statement
  (list_value (plain_value) @keyword))

; Mixins: .name(@param: default) when (guard) { } and .name(); or #ns > .name();
(mixin_definition
  (class_name) @function)

(mixin_definition
  (parameters
    (parameter . (variable) @variable.parameter)))

(rest_parameter
  (variable) @variable.parameter)

(rest_parameter
  "..." @operator)

(mixin_statement
  (function_name
    (class_name) @function))

"when" @keyword

"each" @function.builtin

":extend" @attribute

(extend_statement
  (arguments
    (descendant_selector
      (tag_name) @keyword
      (#eq? @keyword "all"))))

(pseudo_class_selector
  (class_name) @_extend
  (arguments
    (descendant_selector
      (tag_name) @keyword
      (#eq? @keyword "all")))
  (#eq? @_extend "extend"))

; @{name}
(interpolation
  "@{" @punctuation.special
  (plain_value) @variable
  "}" @punctuation.special)

; $prop and ${prop}
(property_value
  [
    "$"
    "${"
    "}"
  ] @punctuation.special)

; @@name
(value_value) @variable

(value_value
  (property_name) @variable)

(merge_identifier) @operator

[
  "["
  "]"
] @punctuation.bracket
