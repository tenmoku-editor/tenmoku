; From tree-sitter-twig, https://github.com/gbprod/tree-sitter-twig, commit
; 2208d2a3c3ee7ef378e97df2e51c18feb7ee9dfc, path queries/injections.scm,
; license MIT. The text between Twig's directives is HTML. Added (T476): the
; template islands, Twig's own code shaded among that HTML
; (`@template.island`, which injecting ignores), and its text.
((content) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))

; Ours (T476): {{ }}, {% %} and {# #}.
(output_directive) @template.island
(statement_directive) @template.island
(comment) @template.island
(content) @template.text
