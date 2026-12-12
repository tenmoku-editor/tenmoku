; Adapted from nvim-verse.nvim at 0f569db0c7dce661f249b5c5513664a696c0d94a,
; https://github.com/PedroSansM/nvim-verse.nvim, path
; tree-sitter-verse/queries/indents.scm, license MIT. Changes, for
; fe-syntax's indent.rs: one pattern for every construct holding an indented
; block, in place of upstream's few; brackets need no captures, so those for
; argument lists, `(`, `{` and `]` are dropped; the empty-header pattern takes
; the place of the unclosed-bracket ones; `else` is a branch only when typed
; inside its `if`'s body; and block and indented comments are added.

; A construct with an indented block (`:`, `=`, `:=`, `=>`) begins at its
; header, even with no rows yet. A braced or `. ` block is left to the
; brackets.
(([
    (macro_call (block) @_block)
    (function_declaration (block) @_block)
    (declaration (block) @_block)
    (set_expression (block) @_block)
    (fat_arrow_expression (block) @_block)
    (is_expression (block) @_block)
    (of_expression (block) @_block)
    (do_expression (block) @_block)
  ] @indent.begin)
  (#not-match? @_block "^[{.]")
  (#set! indent.immediate))

; A header whose block is still empty is often an error.
((ERROR
  ["macro:" "=" ":="] @_open .) @indent.begin
  (#set! indent.immediate))

; The grammar keeps the space after `return` in the `if` that follows it.
;
; An `else` typed inside the body of its `if` lines up with the `if`: it's in
; an `if`'s block, and the statement before it, past any comments, isn't an
; `if` of its own, bare or as a value. Else it already follows its `if`.
((macro_call
  macro: (identifier) @_if
  (block
    (_) @_previous
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-kind-eq? @_previous
    "macro_call" "declaration" "set_expression" "return_expression"
    "line_comment" "block_comment" "indent_comment"))

((macro_call
  macro: (identifier) @_if
  (block
    (macro_call . macro: (identifier) @_macro)
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-match? @_macro "^ *if$"))

((macro_call
  macro: (identifier) @_if
  (block
    (declaration rhs: (_) @_value)
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-kind-eq? @_value "macro_call"))

((macro_call
  macro: (identifier) @_if
  (block
    (declaration !rhs)
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$"))

((macro_call
  macro: (identifier) @_if
  (block
    (declaration rhs: (macro_call macro: (identifier) @_macro))
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-match? @_macro "^ *if$"))

((macro_call
  macro: (identifier) @_if
  (block
    (set_expression rhs: (_) @_value)
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-kind-eq? @_value "macro_call"))

((macro_call
  macro: (identifier) @_if
  (block
    (set_expression rhs: (macro_call macro: (identifier) @_macro))
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-match? @_macro "^ *if$"))

((macro_call
  macro: (identifier) @_if
  (block
    (return_expression (_) @_value)
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-kind-eq? @_value "macro_call"))

((macro_call
  macro: (identifier) @_if
  (block
    (return_expression (macro_call macro: (identifier) @_macro))
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#not-match? @_macro "^ *if$"))

((macro_call
  macro: (identifier) @_if
  (block
    (return_expression) @_return
    .
    [(line_comment) (block_comment) (indent_comment)]*
    .
    (macro_call (else_keyword)) @indent.branch))
  (#match? @_if "^ *if$")
  (#eq? @_return "return"))

; indent.rs lines an `else` up with the nearest `if` before it that's
; indented no more than it, and Enter after one with no body goes a level in
; from that `if`'s row. Before the `else` has a body the `if` is often part of
; one flat error, as when it's nested, with no node around the `else` starting
; at its row.
(else_keyword) @_indent.follows_opener

((identifier) @_indent.opener
  (#match? @_indent.opener "^ *if$"))

; For a flat error that starts at the `if` and opens no other `if`, the
; `else` row's own suggestion is a branch too: indent.rs lines it up with the
; error's first row.
((ERROR
  .
  (identifier) @_if
  .
  (argument_list)
  .
  "macro:"
  (else_keyword) @indent.branch) @_error
  (#match? @_if "^ *if$")
  ; Between them, words, strings, characters and comments, with no `if`
  ; among the words: that `if` would be the `else`'s.
  (#match? @_error
    "^if[^\\n]*:[ \\t]*\\n(?:(?:[A-Za-hj-z_]\\w*|i(?:[A-Za-eg-z0-9_]\\w*)?|if\\w+|[0-9]\\w*)\\b|\"(?:\\\\.|[^\"\\\\\\n])*\"|'(?:\\\\.|[^'\\\\\\n])*'|<#(?:[^#]|#+[^#>])*#+>|#[^\\n]*|<|[^A-Za-z0-9_\"'#<]|')*\\n[ \\t]*else[^\\n]*\\s*$"))

[
  (block_comment)
  (indent_comment)
] @indent.auto
