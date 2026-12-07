;; reassigned query, ours; written for T856, for C and C++ (cpp.scm adds to
;; it). Each capture is the root of a binding or an assignment target: a
;; declarator, which reassigned.rs expands to the name in it. Only locals and
;; parameters are bound: a file's variables never are. Captures:
;;   @param   a parameter, bound only in a function definition (or lambda)
;;            it's of: a prototype's bind nothing
;;   @let     a local's declarator
;;   @final   a `const` (or `constexpr`) local, captured as well as @let:
;;            never marked
;;   @assign  the target of `=`
;;   @update  the target of `+=` and the like, `++` or `--`

(parameter_declaration declarator: (_) @param)

(declaration declarator: (_) @let)
(declaration
  (type_qualifier ["const" "constexpr"])
  declarator: [(identifier) (init_declarator declarator: (identifier))] @final)
(declaration
  declarator: [
    (pointer_declarator (type_qualifier "const"))
    (init_declarator declarator: (pointer_declarator (type_qualifier "const")))
  ] @final)

(assignment_expression left: (_) @assign operator: "=")
(assignment_expression
  left: (_) @update
  operator: ["+=" "-=" "*=" "/=" "%=" "&=" "|=" "^=" "<<=" ">>="])
(update_expression argument: (_) @update)
