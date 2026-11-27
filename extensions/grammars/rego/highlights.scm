; From tree-sitter-rego at da2a1f63cd877efb05d56de61fe516e90012b9a7,
; https://github.com/FallenAngel97/tree-sitter-rego, path queries/highlights.scm,
; license MIT. Changes: drops the file's opening comment and its last pattern,
; which captures @head-var and @output-var (names fe-syntax has no highlight
; for) under an #eq? between them, and moves the `@variable` pattern after the
; parameter ones: the manifest has earlier_patterns_win = true, as upstream's
; tree-sitter style wants, so the more specific captures come first.

[
  (import) 
  (package)
] @module

[
  (with)
  (as)
  (every)
  (some)
  (in)
  (not)
  (and)
  (or)
  (if)
  (contains)
  (else)
  (default)
  "null"
] @keyword

[
  "true"
  "false"
] @boolean

[
  (assignment_operator)
  (bool_operator)
  (arith_operator)
  (bin_operator)
] @operator

[
  (string)
  (raw_string)
] @string

(comment) @comment

(number) @number

(expr_call func_name: (fn_name (var) @function .))

(expr_call func_arguments: (fn_args (expr) @variable.parameter))

(rule_args (term) @variable.parameter)

(term (ref (var))) @variable

[
  (open_paren)
  (close_paren)
  (open_bracket)
  (close_bracket)
  (open_curly)
  (close_curly)
] @punctuation.bracket

(rule (rule_head (var) @attribute))

