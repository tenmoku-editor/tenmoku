; Adapted from nvim-treesitter's runtime/queries/pug/injections.scm at
; 915f2bd3d4e2a33704bfc476b5137e9befa82f3d, license Apache-2.0
; (LICENSE-APACHE), for tree-sitter-pug at
; 13e9195370172c86a8b88184cc358b23b677cc46 (whose repository ships no
; injections query).
;
; Changes:
; - Dropped: the "comment" language, which the editor has not.
; - The Vue attribute pattern's regular expression has `@` where upstream
;   has `\\@`, the same character unescaped.
; - Ours: CSS into a `style.` block's text, and JavaScript into a
;   `script(...).` block's (a bare `script.` is the grammar's script_block,
;   whose javascript node the first pattern takes), each block's lines
;   combined into one layer.

; `-`, `=` and `!=` code, `#{}` and `{{}}` interpolation, conditions,
; iterations, `case`/`when` values, attribute values that are expressions,
; mixin arguments and `script.` blocks.
((javascript) @injection.content
  (#set! injection.language "javascript"))

; Vue's :prop="x", v-bind:x="x", v-if="x" and @event="x".
((attribute_name) @_attribute_name
  (quoted_attribute_value
    (attribute_value) @injection.content)
  (#match? @_attribute_name "^(:|v-bind|v-|@)")
  (#set! injection.language "javascript"))

; style.
;   .card { color: red; }
((tag
  (tag_name) @_tag
  (children
    (content) @injection.content))
  (#eq? @_tag "style")
  (#set! injection.language "css")
  (#set! injection.combined))

; script(type="module").
;   import x from "./x.js";
((tag
  (tag_name) @_tag
  (children
    (content) @injection.content))
  (#eq? @_tag "script")
  (#set! injection.language "javascript")
  (#set! injection.combined))
