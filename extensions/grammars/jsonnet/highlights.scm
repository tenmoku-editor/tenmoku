; From tree-sitter-jsonnet at ddd075f1939aed8147b7aa67f042eda3fce22790,
; https://github.com/sourcegraph/tree-sitter-jsonnet, path
; queries/highlights.scm, license MIT. Later patterns win here, as upstream's
; highlighter takes the last. Changes: Neovim's old capture names are renamed to
; fe-syntax's (@repeat, @conditional and @include to @keyword, @field to
; @property, @parameter to @variable.parameter, @define to @variable); the
; locals patterns (#is?), the (ERROR) pattern, the @text.* captures on field
; quotes and implicit plus, and the locals-only captures are dropped. Keywords
; are captured as tokens ("assert", "error", "import"), not as the nodes that
; hold their operands. "in" is a keyword in comparisons too. Calls are matched
; by their callee, so that arguments aren't coloured as functions; calls
; through std are @function.builtin. Added: "=", member access as @property,
; computed field names as expressions, and the "::", ":::" and "+" of a field.

(id) @variable
((id) @variable.builtin
  (#eq? @variable.builtin "std"))

(comment) @comment

; Literals
(null) @constant.builtin
[
  (true)
  (false)
] @boolean
(number) @number
(string) @string

; Keywords
[
  (local)
  (tailstrict)
  "assert"
  "else"
  "error"
  "for"
  "function"
  "if"
  "import"
  "importstr"
  "in"
  "then"
] @keyword

[
  (dollar)
  (self)
  (super)
] @variable.builtin

; Operators
[
  (multiplicative)
  (additive)
  (bitshift)
  (comparison)
  (equality)
  (bitand)
  (bitxor)
  (bitor)
  (and)
  (or)
  (unaryop)
  "="
] @operator

((comparison) @keyword
  (#eq? @keyword "in"))

; Punctuation
[
  "["
  "]"
  "{"
  "}"
  "("
  ")"
] @punctuation.bracket

[
  "."
  ","
  ";"
  ":"
] @punctuation.delimiter

; Fields: visible (":"), hidden ("::", ":::") and merging ("+:")
[
  "::"
  ":::"
] @punctuation.special
(field
  "+" @punctuation.special)

(fieldname
  (id) @property)
(fieldname
  (string) @property)

; A computed name is an expression.
(fieldname
  "["
  (id) @variable)
(fieldname
  "["
  (string) @string)

; Member access
(fieldaccess
  last: (id) @property)
(fieldaccess_super
  (id) @property)

; Parameters
(param
  identifier: (id) @variable.parameter)
(named_argument
  (id) @variable.parameter
  "=")

; Functions
(bind
  function: (id) @function)
(field
  function: (fieldname
    (id) @function))
(field
  function: (fieldname
    (string) @function))

; Calls
(functioncall
  .
  (id) @function)
(functioncall
  .
  (fieldaccess
    last: (id) @function.method))
(functioncall
  .
  (fieldaccess_super
    (id) @function.method))
(functioncall
  .
  (fieldaccess
    .
    (id) @_std
    last: (id) @function.builtin)
  (#eq? @_std "std"))
