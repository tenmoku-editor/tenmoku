;; reassigned query, ours; written for T475: TypeScript's and TSX's
;; declarations, after javascript.scm, in its captures.

(enum_declaration name: (_) @declare)
(internal_module name: (identifier) @declare)
(abstract_class_declaration name: (_) @declare)
(import_require_clause (identifier) @import)
