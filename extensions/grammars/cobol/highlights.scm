; First-party work for Tenmoku, written against the node names of
; https://github.com/yutaro-sakamoto/tree-sitter-cobol at
; 550020ddf42ef9b718ad897868a9308d2afcda35 (MIT), which ships no highlight
; query: nothing here is copied from another query.
; Later patterns win.
;
; The grammar keeps most keywords hidden (MOVE, IF, PERFORM, PIC, VALUE,
; DIVISION, SECTION, ...): no node of their own. They're coloured through the
; node they belong to, a statement or clause, as @keyword, its own children
; coloured over it; only where that node is on one line, since a node spanning
; lines also spans the sequence area (columns 1-6), the indicator (column 7),
; any comment line and the text past column 72 between them, which the
; external scanner skips as whitespace. So a statement split over lines, and
; the division and section headers of the data and procedure divisions (their
; nodes are the whole division or section), keep their keywords plain.
;
; The scanner also gives comment lines (`*` or `/` in column 7), comment
; entries (AUTHOR. ...) and the text past column 72 no width, so they stay
; plain too; of a literal continued onto another line (`-` in column 7), only
; the last line's part is the string node. `*>` comments are coloured.

; Statements and clauses with hidden keywords, when on one line.
([
  (is_initial)
  (is_common)
  (as_literal)
  (source_computer_paragraph)
  (with_debugging_mode)
  (object_computer_paragraph)
  (object_computer_memory)
  (object_computer_sequence)
  (object_computer_segment)
  (mnemonic_name_clause)
  (special_name_mnemonic_on_off)
  (alphabet_name_clause)
  (symbolic_characters_clause)
  (locale_clause)
  (class_name_clause)
  (class_item)
  (currency_sign_clause)
  (decimal_point_clause)
  (cursor_clause)
  (crt_status_clause)
  (screen_control)
  (event_status)
  (repository_paragraph)
  (repository_name)
  (select_statement)
  (same_clause)
  (multiple_file_tape_clause)
  (apply_clause)
  (assign_clause)
  (access_mode_clause)
  (alternative_record_key)
  (with_dups)
  (collating_sequence_clause)
  (file_status_clause)
  (lock_mode_clause)
  (lock_mode)
  (organization_clause)
  (padding_character_clause)
  (record_delimiter_clause)
  (record_key_clause)
  (relative_key_clause)
  (reserve_clause)
  (sharing_clause)
  (nominal_key_clause)
  (file_description_clause)
  (block_contains_clause)
  (record_clause)
  (label_records_clause)
  (value_of_clause)
  (data_records_clause)
  (linage_clause)
  (linage_footing)
  (linage_top)
  (linage_bottom)
  (recording_mode_clause)
  (code_set_clause)
  (report_clase)
  (constant_entry)
  (redefines_clause)
  (qualified_word)
  (subref)
  (refmod)
  (positive_exp)
  (negative_exp)
  (add_exp)
  (sub_exp)
  (mul_exp)
  (div_exp)
  (pow_exp)
  (external_clause)
  (global_clause)
  (picture_clause)
  (usage_clause)
  (sign_clause)
  (occurs_clause)
  (occurs_key)
  (occurs_indexed)
  (justified_clause)
  (synchronized_clause)
  (blank_clause)
  (based_clause)
  (value_clause)
  (renames_clause)
  (any_length_clause)
  (procedure_type)
  (size)
  (end_program)
  (copy_statement)
  (replacing_clause)
  (start_statement)
  (start_key)
  (stop_statement)
  (accept_statement)
  (at_line_column)
  (line_number)
  (column_number)
  (with_accp_attr)
  (add_statement)
  (on_size_error)
  (not_on_size_error)
  (allocate_statement)
  (alter_statement)
  (call_statement)
  (call_param_omitted)
  (call_param_arg)
  (by_reference)
  (by_content)
  (by_value)
  (size_is_auto)
  (size_is_default)
  (unsigned_size_is)
  (size_is)
  (on_exception)
  (on_overflow)
  (not_on_exception)
  (not_on_overflow)
  (cancel_statement)
  (close_statement)
  (compute_statement)
  (close_option)
  (continue_statement)
  (delete_statement)
  (display_statement)
  (with_clause)
  (disp_attr)
  (scroll_lines)
  (divide_statement)
  (evaluate_header)
  (when)
  (when_other)
  (exit_statement)
  (goback_statement)
  (goto_statement)
  (label)
  (if_header)
  (else_if_header)
  (else_header)
  (expr)
  (is_class)
  (is_not_class)
  (initialize_statement)
  (all_to_value)
  (initialize_category_to_value)
  (initialize_replacing_item)
  (inspect_statement)
  (inspect_tallying)
  (inspect_replacing)
  (replacing_item)
  (replacing_region)
  (inspect_converting)
  (inspect_region)
  (merge_statement)
  (move_statement)
  (arithmetic_x)
  (multiply_statement)
  (open_statement)
  (open_arg)
  (perform_statement_call_proc)
  (perform_statement_loop)
  (perform_option)
  (perform_test)
  (perform_varying)
  (read_statement)
  (with_lock)
  (at_end)
  (not_at_end)
  (release_statement)
  (return_statement)
  (rewrite_statement)
  (search_statement)
  (set_statement)
  (set_environment)
  (set_to)
  (set_up_down)
  (set_to_on_off)
  (set_to_true_false)
  (sort_statement)
  (sort_key)
  (sort_input_using)
  (sort_input_procedure)
  (sort_output_giving)
  (sort_output_procedure)
  (string_statement)
  (string_item)
  (with_pointer)
  (subtract_statement)
  (unstring_statement)
  (unstring_delimited)
  (unstring_into_item)
  (unstring_tallying)
  (use_statement)
  (write_statement)
  (write_lock)
  (write_no_lock)
  (write_option)
  (eop)
  (not_eop)
  (invalid_key)
  (not_invalid_key)
  (next_sentence_statement)
  (function_)
  (func_refmod)
  (func_args)
] @keyword
  (#not-match? @keyword "\n"))

; The keywords that are nodes.
[
  (ADVANCING)
  (AFTER)
  (ALL)
  (ALPHABETIC)
  (ALPHABETIC_LOWER)
  (ALPHABETIC_UPPER)
  (ALPHANUMERIC)
  (ALPHANUMERIC_EDITED)
  (ALSO)
  (AND)
  (ANY)
  (ARGUMENT_NUMBER)
  (ARGUMENT_VALUE)
  (ASCENDING)
  (AUTO)
  (AUTOMATIC)
  (BACKGROUND_COLOR)
  (BEFORE)
  (BELL)
  (BLANK_LINE)
  (BLANK_SCREEN)
  (BLINK)
  (BY)
  (CHAINING)
  (CHARACTERS)
  (CLASS_NAME)
  (COLUMNS)
  (COMMAND_LINE)
  (CORRESPONDING)
  (CRT)
  (CYCLE)
  (DATE)
  (DAY)
  (DAY_OF_WEEK)
  (DEFAULT)
  (DELIMITED)
  (DESCENDING)
  (DISK)
  (DISPLAY)
  (DOWN)
  (DUPLICATES)
  (DYNAMIC)
  (EBCDIC)
  (END_ACCEPT)
  (END_ADD)
  (END_CALL)
  (END_COMPUTE)
  (END_DELETE)
  (END_DISPLAY)
  (END_DIVIDE)
  (END_EVALUATE)
  (END_IF)
  (END_MULTIPLY)
  (END_PERFORM)
  (END_READ)
  (END_RETURN)
  (END_REWRITE)
  (END_SEARCH)
  (END_START)
  (END_STRING)
  (END_SUBTRACT)
  (END_UNSTRING)
  (END_WRITE)
  (ENVIRONMENT)
  (ENVIRONMENT_VALUE)
  (EOL)
  (EOS)
  (ERASE)
  (ESCAPE)
  (EXCLUSIVE)
  (EXTEND)
  (EXTERNAL)
  (FD)
  (FILE)
  (FILE_ID)
  (FILLER)
  (FIRST)
  (FOREGROUND_COLOR)
  (FOREVER)
  (FULL)
  (GLOBAL)
  (HIGHLIGHT)
  (IGNORE)
  (INDEXED)
  (INITIALIZED)
  (INPUT)
  (I_O)
  (KEY)
  (LEADING)
  (LEFT)
  (LENGTH)
  (LINE)
  (LINES)
  (LOCK)
  (LOWLIGHT)
  (MANUAL)
  (NATIONAL_EDITED)
  (NATIVE)
  (NEGATIVE)
  (NEXT)
  (NO)
  (NOT)
  (NUMERIC)
  (NUMERIC_EDITED)
  (OFF)
  (OMITTED)
  (ON)
  (ONLY)
  (OPTIONAL)
  (OR)
  (OUTPUT)
  (OVERLINE)
  (PAGE)
  (PARAGRAPH)
  (PERFORM)
  (POSITION)
  (POSITIVE)
  (PREVIOUS)
  (PRINTER)
  (PROCEDURE)
  (PROCEED)
  (PROGRAM)
  (PROMPT)
  (RANDOM)
  (READ)
  (RECORD)
  (REEL)
  (REFERENCE)
  (RELATIVE)
  (REMOVAL)
  (REQUIRED)
  (REVERSE_VIDEO)
  (REWIND)
  (RIGHT)
  (ROUNDED)
  (SCROLL)
  (SD)
  (SECTION)
  (SEPARATE)
  (SEQUENTIAL)
  (SIGNED)
  (SIZE)
  (SORT)
  (SORT_MERGE)
  (SOURCE)
  (STANDARD)
  (STANDARD_1)
  (STANDARD_2)
  (SUPPRESS)
  (THRU)
  (TIME)
  (TO)
  (TRAILING)
  (UNDERLINE)
  (UNIT)
  (UNSIGNED)
  (UP)
  (UPDATE)
  (UPON)
  (USING)
  (VALUE)
  (VARYING)
  (WAIT)
  (WORDS)
  (YYYYDDD)
  (YYYYMMDD)
  (AND_EQ)
  (AND_GE)
  (AND_GT)
  (AND_LE)
  (AND_LT)
  (AND_NE)
  (OR_EQ)
  (OR_GE)
  (OR_GT)
  (OR_LE)
  (OR_LT)
  (OR_NE)
  (NOT_ALPHABETIC)
  (NOT_ALPHABETIC_LOWER)
  (NOT_ALPHABETIC_UPPER)
  (NOT_CLASS_NAME)
  (NOT_NEGATIVE)
  (NOT_NUMERIC)
  (NOT_OMITTED)
  (NOT_POSITIVE)
  (NOT_ZERO)
] @keyword

; Data names, and the names of programs, paragraphs and copybooks.
(WORD) @variable

(program_name) @module

(entry_name) @variable

((entry_name) @keyword
  (#match? @keyword "^[fF][iI][lL][lL][eE][rR]$"))

; An 88-level item names a condition.
(data_description
  (level_number) @_level
  .
  (entry_name) @constant
  (#eq? @_level "88"))

(level_number) @number

(paragraph_header) @function.definition

(section_header) @function.definition

(perform_procedure
  (label
    (qualified_word
      (WORD) @function)))

(goto_statement
  (label
    (qualified_word
      (WORD) @function)))

(copy_statement
  (WORD) @module)

(MNEMONIC_NAME) @variable.builtin

; PICTURE strings and USAGE types.
[
  (picture_x)
  (picture_9)
  (picture_a)
  (picture_n)
  (picture_edit)
] @type

[
  (BINARY)
  (BINARY_CHAR)
  (BINARY_C_LONG)
  (BINARY_DOUBLE)
  (BINARY_LONG)
  (BINARY_SHORT)
  (COMP)
  (COMPUTATIONAL)
  (COMP_1)
  (COMP_2)
  (COMP_3)
  (COMP_4)
  (COMP_5)
  (COMP_X)
  (PACKED_DECIMAL)
  (INDEX)
  (NATIONAL)
  (POINTER)
  (PROGRAM_POINTER)
  (SIGNED_INT)
  (SIGNED_LONG)
  (SIGNED_SHORT)
  (UNSIGNED_INT)
  (UNSIGNED_LONG)
  (UNSIGNED_SHORT)
] @type.builtin

(usage_clause
  (DISPLAY) @type.builtin)

; Intrinsic functions.
[
  (CONCATENATE_FUNC)
  (CURRENT_DATE_FUNC)
  (LOCALE_DT_FUNC)
  (LOWER_CASE_FUNC)
  (NUMVALC_FUNC)
  (REVERSE_FUNC)
  (SUBSTITUTE_CASE_FUNC)
  (SUBSTITUTE_FUNC)
  (TRIM_FUNCTION)
  (UPPER_CASE_FUNC)
  (WHEN_COMPILED_FUNC)
] @function.builtin

(function_
  (WORD) @function.builtin)

; Figurative constants.
[
  (ZERO)
  (ZEROS)
  (SPACE)
  (HIGH_VALUE)
  (LOW_VALUE)
  (QUOTE)
  (TOK_NULL)
  (TRUE)
  (FALSE)
] @constant.builtin

; Literals.
[
  (string)
  (x_string)
  (n_string)
  (h_string)
] @string

[
  (integer)
  (decimal)
] @number

; Operators and punctuation.
[
  (eq)
  (ne)
  (lt)
  (gt)
  (le)
  (ge)
] @operator

[
  "+"
  "-"
  "*"
  "/"
  "**"
  "^"
  "&"
  "="
  "<"
  "<="
  ">"
  ">="
] @operator

[
  "("
  ")"
] @punctuation.bracket

[
  "."
  ":"
  (period)
] @punctuation.delimiter

(comment) @comment
