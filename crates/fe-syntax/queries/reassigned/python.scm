;; reassigned query, ours; written for T475. Each capture is the root of a
;; binding or an assignment target: an identifier or a pattern, which
;; reassigned.rs expands to the names in it. Captures:
;;   @param          a parameter (identifier, default, typed or splat)
;;   @write          an assignment's, a `for`'s or an `as`'s target
;;   @update         an augmented assignment's target
;;   @walrus         a `:=` target, bound outside any comprehension
;;   @comprehension  a comprehension's `for` target, bound inside it
;;   @declare        a def's or class's name, which shadows but is never
;;                   marked
;;   @import         an imported name
;;   @global @nonlocal  a name a `global` or `nonlocal` statement declares
;;   @dynamic        what makes resolution unsure: a star import, `exec`,
;;                   `eval`, `globals`

(parameters (_) @param)
(lambda_parameters (_) @param)

(assignment left: (_) @write)
(augmented_assignment left: (_) @update)
(for_statement left: (_) @write)
(as_pattern alias: (as_pattern_target) @write)
(named_expression name: (identifier) @walrus)
(for_in_clause left: (_) @comprehension)

(function_definition name: (identifier) @declare)
(class_definition name: (identifier) @declare)

(import_statement name: (dotted_name . (identifier) @import))
(import_statement name: (aliased_import alias: (identifier) @import))
(import_from_statement name: (dotted_name (identifier) @import))
(import_from_statement name: (aliased_import alias: (identifier) @import))

(global_statement (identifier) @global)
(nonlocal_statement (identifier) @nonlocal)

(wildcard_import) @dynamic
(call
  function: (identifier) @dynamic
  (#any-of? @dynamic "exec" "eval" "globals"))
