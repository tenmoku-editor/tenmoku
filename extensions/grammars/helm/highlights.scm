; Written for this repository. Everything down to "Helm" below is gotmpl's
; extensions/grammars/gotmpl/highlights.scm (ours, adapted from
; tree-sitter-go-template's queries/highlights.scm at
; 06b2fd2ac32a7be71cdcf925eeeb868a68e2acde, license MIT, less its
; `(ERROR) @error` and duplicated `ge`), unchanged: the helm dialect is the
; same parser under its own name, and its builtins include printf. The "Helm" section is ours:
; Helm's and Sprig's functions as builtins, and the .Values, .Release,
; .Chart, .Capabilities, .Template and .Files heads, also after `$`.

; Identifiers

[
    (field)
    (field_identifier)
] @property

(variable) @variable

; Function calls

(function_call
  function: (identifier) @function)

(method_call
  method: (selector_expression
    field: (field_identifier) @function))

; Operators

"|" @operator
":=" @operator

; Builtin functions

((identifier) @function.builtin
 (#match? @function.builtin "^(and|call|html|index|slice|js|len|not|or|print|printf|println|urlquery|eq|ne|lt|ge|gt)$"))

; Delimiters

"." @punctuation.delimiter
"," @punctuation.delimiter

"{{" @punctuation.bracket
"}}" @punctuation.bracket
"{{-" @punctuation.bracket
"-}}" @punctuation.bracket
")" @punctuation.bracket
"(" @punctuation.bracket

; Keywords

"else" @keyword
"if" @keyword
"range" @keyword
"with" @keyword
"end" @keyword
"template" @keyword
"define" @keyword
"block" @keyword

; Literals

[
  (interpreted_string_literal)
  (raw_string_literal)
  (rune_literal)
] @string

(escape_sequence) @string.special

[
  (int_literal)
  (float_literal)
  (imaginary_literal)
] @number

[
  (true)
  (false)
  (nil)
] @constant.builtin

(comment) @comment

; Helm

; Helm's and Sprig's functions, called. A field or selector of the same name
; (`.Values.list`) is a field_identifier or a field's name, not a call.
(function_call
  function: (identifier) @function.builtin
  (#match? @function.builtin "^(include|tpl|required|toYaml|fromYaml|toJson|fromJson|nindent|indent|quote|squote|default|empty|coalesce|lookup|b64enc|b64dec|sha256sum|trim|trimPrefix|trimSuffix|trunc|toString|upper|lower|replace|semverCompare|list|dict|merge|hasKey|get|set|ternary|fail)$"))

; The built-in objects: {{ .Values.x }} and {{ $.Values.x }}.
(field
  name: (identifier) @variable.builtin
  (#match? @variable.builtin "^(Values|Release|Chart|Capabilities|Template|Files)$"))

(selector_expression
  operand: (variable) @_root
  field: (field_identifier) @variable.builtin
  (#eq? @_root "$")
  (#match? @variable.builtin "^(Values|Release|Chart|Capabilities|Template|Files)$"))
