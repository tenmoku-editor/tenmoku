; Written for this repository, shaped as Twig's; tree-sitter-go-template at
; 06b2fd2ac32a7be71cdcf925eeeb868a68e2acde has no queries/injections.scm.
; The text between actions is HTML. A lone "-" is its own node
; (yaml_no_injection_text), text all the same.
([(text) (yaml_no_injection_text)] @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))

; The actions and comments, the template islands shaded among that HTML
; (`@template.island`, which injecting ignores). The grammar has no node for
; one action, so as EJS does: the whole template less its text
; (`@template.text`).
(template) @template.island
[(text) (yaml_no_injection_text)] @template.text
