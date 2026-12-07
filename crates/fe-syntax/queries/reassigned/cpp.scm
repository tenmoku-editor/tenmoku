;; reassigned query, ours; written for T856: C++'s bindings, after c.scm, in
;; its captures. A reference is @final: assigning through it writes what it
;; refers to, never the reference.

(optional_parameter_declaration declarator: (_) @param)
(variadic_parameter_declaration declarator: (_) @param)
(catch_clause
  parameters: (parameter_list (parameter_declaration declarator: (_) @catch)))
(for_range_loop declarator: (_) @let)

(declaration declarator: (init_declarator declarator: (reference_declarator)) @final)
(declaration declarator: (reference_declarator) @final)
(parameter_declaration declarator: (reference_declarator) @final)
(optional_parameter_declaration declarator: (reference_declarator) @final)
(variadic_parameter_declaration declarator: (reference_declarator) @final)
(for_range_loop declarator: (reference_declarator) @final)
(for_range_loop
  (type_qualifier ["const" "constexpr"])
  declarator: (identifier) @final)
