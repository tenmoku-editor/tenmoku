; From tree-sitter-asm at 839741fef4dab5128952334624905c82b40c7133,
; https://github.com/RubixDev/tree-sitter-asm, path queries/asm/highlights.scm,
; licence MIT (the grammar's own, see LICENSE). nvim-treesitter's copy is the
; same query, so this is the grammar's own file and no LICENSE-APACHE is needed.
; Changes: Neovim's `@spell` is dropped (fe-syntax has no such highlight), and
; `@number.float` is written `@number`, the name in fe-syntax's vocabulary.
; - `(reg)`, which the grammar makes of any bare word operand, is a register
;   only when its text names one (x86, ARM, AArch64, RISC-V, or AT&T's `%`
;   prefix). A register is `@type.builtin`: in Yohen, Hakuji, Tenmoku Dark and
;   Light it differs from the text colour and from instructions, labels,
;   numbers and keywords. `variable.builtin` is the text colour in Yohen and
;   Hakuji, `constant.builtin` is the number colour, and `variable.member` is
;   drawn as a property, which is the label colour in Yohen and Hakuji.
; - Any other `(reg)` or `(ident)` is a symbol reference, `@label`, as its
;   definition is.
; - Directives are `@keyword`, not `@function.builtin`: `(meta kind:)`, and
;   NASM's bare `section`, `segment`, `global` and `extern`, which the grammar
;   parses as instructions.
; This file's earlier patterns win (extension.toml).

; General
(label
  [(ident) (word)] @label)

; Registers, in either case (MASM writes `EAX`): AT&T's `%` names; x86's
; general-purpose, instruction pointer, segment, vector, mask, x87, control and
; debug registers; ARM's, AArch64's and RISC-V's.
((reg) @type.builtin
  (#match? @type.builtin "(?i)^(%.+|[a-d][lhx]|[re]([a-d]x|si|di|bp|sp|ip)|si|di|bp|(si|di|bp|sp)l|r([0-9]|1[0-5])|r([89]|1[0-5])[bwd]|[c-gs]s|[xyz]mm([12]?[0-9]|3[01])|k[0-7]|st[0-7]|[cd]r([0-9]|1[0-5])|sp|lr|pc|fp|ip|cpsr|[xvbhsdq]([12]?[0-9]|3[01])|w([12]?[0-9]|30)|[wx]zr|zero|ra|gp|tp|t[0-6]|s([0-9]|1[01])|a[0-7]|f([12]?[0-9]|3[01]))$"))

; An AArch64 vector register with its arrangement (`v0.4s`) is no `(reg)`.
((ident) @type.builtin
  (#match? @type.builtin "(?i)^v([12]?[0-9]|3[01])[.][0-9]*[bhsdq]$"))

; Symbol references
(reg) @label

(ident) @label

; Directives
(meta
  kind: (_) @keyword)

(instruction
  kind: (word) @keyword
  (#match? @keyword "(?i)^(section|segment|global|extern)$"))

(instruction
  kind: (_) @function.builtin)

(const
  name: (word) @constant)

; Comments
[
  (line_comment)
  (block_comment)
] @comment

; Literals
(int) @number

(float) @number

(string) @string

; Keywords
[
  "byte"
  "word"
  "dword"
  "qword"
  "ptr"
  "rel"
  "label"
  "const"
] @keyword

; Operators & Punctuation
[
  "+"
  "-"
  "*"
  "/"
  "%"
  "|"
  "^"
  "&"
] @operator

[
  "("
  ")"
  "["
  "]"
] @punctuation.bracket

[
  ","
  ":"
] @punctuation.delimiter
