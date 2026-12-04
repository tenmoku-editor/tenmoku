; Ours, for tree-sitter-handlebars at 6cf6821144efca0ba9327497f0523f5ebc04abef
; (upstream ships no injections.scm): the grammar's `text` node is exactly the
; non-template content, which is HTML.
((text) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))

; Ours (T810): Handlebars' own code, the template islands shaded among its
; HTML (`@template.island`, which injecting ignores): the whole template less
; its text (`@template.text`), so {{ }}, {{{ }}}, blocks' openings and
; closings, partials and comments. A {{{{raw}}}} block's body is text, printed
; as it is.
(template) @template.island
(text) @template.text
(raw_block_content) @template.text
