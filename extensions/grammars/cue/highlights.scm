; Upstream: eonpatapon/tree-sitter-cue queries/highlights.scm at
; eefee1c1ee76ccf0d7880814155b67c1738d5f89, under the grammar's MIT licence (LICENSE).
; Dropped: the [ "<" ">" ] @punctuation.bracket pattern, which overrode the
; comparison operators. Added: field patterns for the names inside optional (a?:) and required (a!:)
; labels. Changed: the #any-of? self pattern is a #match? (fe-syntax doesn't apply
; #any-of?); (multiplier) is @number (no symbol class); the interpolation
; pattern's @none becomes @embedded on the interpolation (non-native grammars
; may not capture @none), and @spell and @error are dropped. Later
; patterns win here, as upstream's highlighter takes the last.

; Includes

[
  "package"
  "import"
] @include

; Namespaces

(package_identifier) @namespace

(import_spec ["." "_"] @punctuation.special)

[
  (attr_path)
  (package_path)
] @text.uri ;; In attributes

; Attributes

(attribute) @attribute

; Conditionals

[
  "if"
  "else"
  "otherwise"
  "fallback"
] @conditional

; Repeats

[
  "for"
] @repeat

(for_clause "_" @punctuation.special)

; Keywords

[
  "let"
  "try"
] @keyword

"func" @keyword.function

[
  "in"
] @keyword.operator

; Operators

[
  "+"
  "-"
  "*"
  "/"
  "|"
  "&"
  "||"
  "&&"
  "=="
  "!="
  "<"
  "<="
  ">"
  ">="
  "=~"
  "!~"
  "!"
  "="
  "~"
  "->"
] @operator

; Variables, which the more specific patterns below override, since a
; later pattern takes precedence

(identifier) @variable

; Fields & Properties

(field
  (label
  (identifier) @field))

(field
  (label
    [(optional (identifier) @field "?") (required (identifier) @field)]))

(selector_expression
  (_)
  (identifier) @property)

; Functions

(call_expression
  function: (identifier) @function.call)
(call_expression
  function: (selector_expression
  (_)
  (identifier) @function.call))
(call_expression
  function: (builtin_function) @function.call)

(builtin_function) @function.builtin

; Parameters

(parameter
  name: (identifier) @parameter)

(labeled_argument
  label: (identifier) @parameter)

; Builtin variables

((identifier) @variable.builtin
  (#match? @variable.builtin "^(self|__self)$"))

(call_expression
  function: (identifier) @function.builtin
  (#eq? @function.builtin "validator"))

; Types

(primitive_type) @type.builtin

((identifier) @type
  (#match? @type "^(#|_#)"))

[
  (slice_type)
  (pointer_type)
] @type ;; In attributes

; Punctuation

[
  ","
  ":"
] @punctuation.delimiter

[ "{" "}" ] @punctuation.bracket

[ "[" "]" ] @punctuation.bracket

[ "(" ")" ] @punctuation.bracket

[
  (ellipsis)
  "?"
  "!"
] @punctuation.special

(list_lit "#" @punctuation.special)

(struct_lit "#" @punctuation.special)

(spread_expression "..." @operator)

; Literals

(string) @string

[
  (escape_char)
  (escape_unicode)
] @string.escape

(number) @number

(float) @float

(multiplier) @number

(boolean) @boolean

[
  (null)
  (top)
  (bottom)
] @constant.builtin

; Interpolations

(interpolation) @embedded

(interpolation "\\(" @punctuation.special ")" @punctuation.special)

(interpolation "\\(" (identifier) @variable ")")

; Comments

(comment) @comment
