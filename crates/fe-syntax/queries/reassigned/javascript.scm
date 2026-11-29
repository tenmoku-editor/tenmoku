;; reassigned query, ours; written for T475, for JavaScript, TypeScript and
;; TSX (typescript.scm adds to it). Each capture is the root of a binding or
;; an assignment target: an identifier or a destructuring pattern, which
;; reassigned.rs expands to the names in it. Captures:
;;   @let @const @var  a declarator's name, by keyword
;;   @param            a parameter (identifier, pattern, default or TS
;;                     required/optional parameter)
;;   @catch            a catch clause's parameter
;;   @declare          a function, class or other declaration's name, which
;;                     shadows but is never marked
;;   @named            a function expression's own name, bound inside it
;;   @import           an imported name
;;   @assign           the target of `=` or of a `for (x of …)` without a
;;                     keyword
;;   @update           the target of `+=` and the like, `++` or `--`
;;   @dynamic          what makes resolution unsure: `with`, a direct `eval`
;; javascript-using.scm has what only JavaScript's grammar has.

(lexical_declaration kind: "let" (variable_declarator name: (_) @let))
(lexical_declaration kind: "const" (variable_declarator name: (_) @const))
(variable_declaration (variable_declarator name: (_) @var))

(for_in_statement kind: "let" left: (_) @let)
(for_in_statement kind: "const" left: (_) @const)
(for_in_statement kind: "var" left: (_) @var)
(for_in_statement !kind left: (_) @assign)

(formal_parameters (_) @param)
(arrow_function parameter: (identifier) @param)
(catch_clause parameter: (_) @catch)

(function_declaration name: (_) @declare)
(generator_function_declaration name: (_) @declare)
(class_declaration name: (_) @declare)
(function_expression name: (identifier) @named)
(generator_function name: (identifier) @named)

(import_clause (identifier) @import)
(namespace_import (identifier) @import)
(import_specifier !alias name: (identifier) @import)
(import_specifier alias: (identifier) @import)

(assignment_expression left: (_) @assign)
(augmented_assignment_expression left: (_) @update)
(update_expression argument: (_) @update)

(with_statement) @dynamic
(call_expression
  function: (identifier) @dynamic
  (#eq? @dynamic "eval"))
