;; reassigned query, ours; written for T856. Each capture is the root of a
;; binding or an assignment target. Only locals and parameters are bound: a
;; class's fields never are. Captures:
;;   @param   a method's, constructor's or lambda's parameter
;;   @let     a local, a `for (T x : …)` or `instanceof` pattern variable
;;   @catch   a catch clause's parameter
;;   @final   a `final` one, or a resource, captured as well: never marked
;;   @assign  the target of `=`
;;   @update  the target of `+=` and the like, `++` or `--`

(method_declaration
  parameters: (formal_parameters
    [(formal_parameter name: (_) @param)
     (spread_parameter (variable_declarator name: (_) @param))]))
(constructor_declaration
  parameters: (formal_parameters
    [(formal_parameter name: (_) @param)
     (spread_parameter (variable_declarator name: (_) @param))]))
(lambda_expression
  parameters: (formal_parameters (formal_parameter name: (_) @param)))
(lambda_expression parameters: (inferred_parameters (identifier) @param))
(lambda_expression parameters: (identifier) @param)

(local_variable_declaration declarator: (variable_declarator name: (_) @let))
(enhanced_for_statement name: (_) @let)
(instanceof_expression name: (identifier) @let)
(catch_formal_parameter name: (_) @catch)
(resource name: (_) @let @final)

(formal_parameter (modifiers "final") name: (_) @final)
(spread_parameter (modifiers "final") (variable_declarator name: (_) @final))
(local_variable_declaration
  (modifiers "final")
  declarator: (variable_declarator name: (_) @final))
(enhanced_for_statement (modifiers "final") name: (_) @final)
(catch_formal_parameter (modifiers "final") name: (_) @final)

(assignment_expression left: (_) @assign operator: "=")
(assignment_expression
  left: (_) @update
  operator: ["+=" "-=" "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>=" ">>>="])
(update_expression (_) @update)
