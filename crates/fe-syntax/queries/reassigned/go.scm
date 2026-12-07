;; reassigned query, ours; written for T856. Each capture is the root of a
;; binding or an assignment target, which reassigned.rs expands to the names
;; in it. Only locals and parameters are bound: a package's variables never
;; are. Captures:
;;   @param   a function's, method's, receiver's or literal's parameter
;;   @let     a `var`, a named result, a `:=` range, receive or type switch
;;            alias
;;   @short   a `:=` name, which is a write only if its scope hasn't bound
;;            the name already
;;   @const   a `const` name, which shadows but is never marked
;;   @assign  the target of `=`
;;   @update  the target of `+=` and the like, `++` or `--`
;; The blank identifier `_` binds nothing.

(function_declaration
  parameters: (parameter_list
    [(parameter_declaration name: (identifier) @param)
     (variadic_parameter_declaration name: (identifier) @param)]))
(method_declaration
  parameters: (parameter_list
    [(parameter_declaration name: (identifier) @param)
     (variadic_parameter_declaration name: (identifier) @param)]))
(method_declaration
  receiver: (parameter_list (parameter_declaration name: (identifier) @param)))
(func_literal
  parameters: (parameter_list
    [(parameter_declaration name: (identifier) @param)
     (variadic_parameter_declaration name: (identifier) @param)]))

(function_declaration
  result: (parameter_list (parameter_declaration name: (identifier) @let)))
(method_declaration
  result: (parameter_list (parameter_declaration name: (identifier) @let)))
(func_literal
  result: (parameter_list (parameter_declaration name: (identifier) @let)))

((var_spec name: (identifier) @let) (#not-eq? @let "_"))
(const_spec name: (identifier) @const)

(short_var_declaration
  left: (expression_list
    (identifier) @short
    (#not-eq? @short "_")))
(range_clause
  left: (expression_list (identifier) @let (#not-eq? @let "_"))
  ":=")
(receive_statement
  left: (expression_list (identifier) @let (#not-eq? @let "_"))
  ":=")
(type_switch_statement alias: (expression_list (identifier) @let))

(assignment_statement left: (expression_list (_) @assign) operator: "=")
(assignment_statement
  left: (expression_list (_) @update)
  operator: ["+=" "-=" "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>=" "&^="])
(range_clause left: (expression_list (_) @assign) "=")
(receive_statement left: (expression_list (_) @assign) "=")
(inc_statement (_) @update)
(dec_statement (_) @update)
