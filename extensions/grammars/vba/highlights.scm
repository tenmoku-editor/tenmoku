; From tree-sitter-vba 0.14.5 (npm tarball; tag v0.14.5, commit
; 83c5c3c3c7210468fb6745b585b5fb6532aa2376),
; https://github.com/harumiWeb/tree-sitter-vba, path queries/highlights.scm,
; license MIT. Changes: this header; CRLF line endings made LF; the block marked
; "Added for this app" below. Later patterns win, as in Neovim: the statement-wide
; @keyword captures come before the specific ones.

(case_expression) @keyword

(comment) @comment

(string_literal) @string
(number_literal) @number
(line_number_literal) @label
(boolean_literal) @constant.builtin
(nothing_literal) @constant.builtin
(null_literal) @constant.builtin
(empty_literal) @constant.builtin
(date_literal) @constant
(guid_literal) @constant.builtin

(attribute_statement) @keyword
(option_statement) @keyword
(implements_statement) @keyword
(type_declaration) @keyword
(enum_declaration) @keyword
(declare_sub_statement) @keyword
(declare_function_statement) @keyword
(preprocessor_const) @keyword
(preprocessor_if) @keyword
(preprocessor_elseif) @keyword
(preprocessor_else) @keyword
(frm_begin_property_block) @keyword
(visibility) @keyword
(static_modifier) @keyword
(with_events_modifier) @keyword
(ptrsafe_modifier) @keyword
(byval_modifier) @keyword
(byref_modifier) @keyword
(optional_modifier) @keyword
(paramarray_modifier) @keyword
(get_accessor) @keyword
(let_accessor) @keyword
(set_accessor) @keyword
(as_type_clause) @keyword
(line_continuation) @punctuation.special

(if_statement) @keyword
(single_line_if_statement) @keyword
(elseif_fragment) @keyword
(else_fragment) @keyword
(end_if_fragment) @keyword
(select_statement) @keyword
(case_clause) @keyword
(for_statement) @keyword
(for_each_statement) @keyword
(do_statement) @keyword
(do_condition) @keyword
(while_statement) @keyword
(with_statement) @keyword
(exit_statement) @keyword
(on_error_statement) @keyword
(resume_statement) @keyword
(goto_statement) @keyword
(line_number_statement) @keyword
(redim_statement) @keyword
(erase_statement) @keyword
(open_statement) @keyword
(input_statement) @keyword
(line_input_statement) @keyword
(print_statement) @keyword
(write_statement) @keyword
(debug_print_statement) @keyword
(close_statement) @keyword
(set_statement) @keyword
(let_statement) @keyword
(new_expression) @keyword
(addressof_expression) @keyword
(condition_binary_expression) @operator
(comparison_operator) @operator

; Added for this app (not upstream): upstream colours only some statements as
; keywords, and its statement-wide captures above also cover the identifiers
; and punctuation inside them, so those are claimed again below. The grammar
; names no keyword tokens, so a statement's keywords can only be captured with
; the statement.
(sub_declaration) @keyword
(function_declaration) @keyword
(property_get_declaration) @keyword
(property_let_declaration) @keyword
(property_set_declaration) @keyword
(conditional_sub_declaration) @keyword
(conditional_function_declaration) @keyword
(conditional_property_declaration) @keyword
(end_sub_statement) @keyword
(end_function_statement) @keyword
(end_property_statement) @keyword
(end_statement) @keyword
(stop_statement) @keyword
(beep_statement) @keyword
(reset_statement) @keyword
(variable_declaration) @keyword
(const_declaration) @keyword
(def_type_statement) @keyword
(event_declaration) @keyword
(raise_event_statement) @keyword
(name_statement) @keyword
(on_goto_statement) @keyword
(identifier) @variable
["(" ")"] @punctuation.bracket
["," ":" ";" "."] @punctuation.delimiter
["+" "-" "*" "/" "\\" "^" "&" "=" "<" "<=" "<>" ">" ">=" ":="] @operator

(type_expression) @type
(dotted_type_expression) @type
(file_mode) @keyword
(file_access) @keyword
(file_lock) @keyword

(type_declaration
  name: (identifier) @type)

(enum_declaration
  name: (identifier) @type)

(type_member
  name: (identifier) @property)

(enum_member
  name: (identifier) @constant)

(label_statement
  name: (identifier) @label)

(label_statement
  name: (line_number_literal) @label)

(line_number_statement
  number: (line_number_literal) @label)

(named_argument
  name: (identifier) @variable.parameter)

(addressof_expression
  target: (identifier) @function)

(declare_sub_statement
  name: (identifier) @function)

(declare_function_statement
  name: (identifier) @function)

(sub_declaration
  name: (identifier) @function)

(function_declaration
  name: (identifier) @function)

(property_get_declaration
  name: (identifier) @function)

(property_let_declaration
  name: (identifier) @function)

(property_set_declaration
  name: (identifier) @function)

(qualified_member_expression
  member: (identifier) @property)

(implicit_member_expression
  member: (identifier) @property)

(call_statement
  callee: (identifier) @function.call)

(call_statement
  callee: (qualified_member_expression
    member: (identifier) @function.method.call))

(call_statement
  callee: (implicit_member_expression
    member: (identifier) @function.method.call))

(call_expression
  function: (identifier) @function.call)

(call_expression
  function: (qualified_member_expression
    member: (identifier) @function.method.call))

(call_expression
  function: (implicit_member_expression
    member: (identifier) @function.method.call))

(parameter
  name: (identifier) @variable.parameter)

(variable_declarator
  name: (identifier) @variable)

(const_declarator
  name: (identifier) @constant)

(attribute_statement
  name: (identifier) @property)

(frm_begin_block
  name: (identifier) @type)

(frm_begin_property_block
  name: (identifier) @property)

(frm_property_statement
  name: (_) @property)
