; From nvim-verse.nvim at 0f569db0c7dce661f249b5c5513664a696c0d94a,
; https://github.com/PedroSansM/nvim-verse.nvim, path
; tree-sitter-verse/queries/highlights.scm, license MIT (the grammar's own
; repository and LICENSE). Changes: drops the `@spell` captures and the three
; patterns that colour a block's ':' with `#offset!`, which fe-syntax doesn't
; support. Upstream ranks some patterns with `(#set! "priority" N)`, which
; fe-syntax ignores; here the later pattern wins (earlier_patterns_win =
; false), so those patterns are moved, unchanged but for the `#set!`, to the
; end of the file in ascending order of priority (200, 201, 250, 300),
; keeping upstream's order within each, with the comments above them.
; Adds, last so that they win, "Tenmoku additions": an interpolation's
; braces as punctuation.special and enum members as constants (upstream's
; own patterns for both lose to later, general ones, in Neovim too), and the
; collection of a parenthesised `for (Item : Items)` as a variable, not a
; type.

; ===========================================================================
; Verse tree-sitter highlights
; ===========================================================================

; ---------------------------------------------------------------------------
; Comments
; ---------------------------------------------------------------------------

(line_comment) @comment
(block_comment) @comment
(indent_comment) @comment

; ---------------------------------------------------------------------------
; Literals
; ---------------------------------------------------------------------------

(string
  ["\"" "\""] @string)
(string_fragment) @string
(escape_sequence) @string.escape
(string_template
  ["{" "}"] @punctuation.special)
(string_template
  (identifier) @variable)
(char) @string
(integer) @number
(float) @number
(logic_literal) @boolean
(path_literal) @string.special.path

; ---------------------------------------------------------------------------
; Functions and methods
; ---------------------------------------------------------------------------

; Free function declarations
(function_declaration
  name: (identifier) @function
  (#not-match? @function "^(spawn|race|sync|rush|branch|block|defer|option|loop|using|map|array|profile|not|logic|if|then|else|for|first|do|return|case)$"))

; Constructor-like function (has <constructor> attribute)
(function_declaration
  name: (_) @constructor
  name: (_
    attributes: (attributes
      (identifier) @_attr
      (#eq? @_attr "constructor"))))

; Function calls
(function_call
  function: (identifier) @function.call
  (#not-match? @function.call "^(if|then|else|for|first|loop|do|return|and|or|not|case|spawn|race|sync|rush|branch|block|defer|option|using|map|array|profile|logic|enum|module|class|interface|struct|tuple|type)$"))

; Parametric types in type_hint position: awaitable(), awaitable(int), etc.
(declaration
  type_hint: (function_call
    function: (identifier) @type))

(declaration
  type_hint: (function_call
    function: (field_expression
      field: (identifier) @type)))

; Type arguments inside parametric type hints
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (identifier) @type)))

; ---------------------------------------------------------------------------
; Variables and constants
; ---------------------------------------------------------------------------

; Inferred / typed declaration — treat PascalCase as constants, others as vars
(declaration
  (var_keyword) @keyword
  lhs: "("*
  lhs: (identifier) @variable)

; var after @decorator parsed as ERROR — still treat LHS as variable
(declaration
  (ERROR) @keyword
  lhs: (identifier) @variable)

(declaration
  lhs: "("*
  lhs: (identifier) @constant)

; set expression LHS / RHS
(set_expression
  lhs: (identifier) @variable)
(set_expression
  lhs: (field_expression
    field: (identifier) @variable.member))
; rhs: field doesn't propagate through _inline_body inline rule — use child match
(set_expression
  (identifier) @variable)

; Parenthesized identifier, e.g. `= (SomeValue)` or tuple members `(A, B)`
(sequence_expression
  (identifier) @variable)

; Receiver in extension method — (Self: MyClass)
(function_declaration
  name: (field_expression
    target: (_
      (declaration
        lhs: (identifier) @variable.parameter))))

; ---------------------------------------------------------------------------
; Types
; ---------------------------------------------------------------------------

; Type hint in parentheses (field query broken for paren case): Foo : (\n  bar) = ...
; Match ":" "(" identifier ")" structurally to avoid capturing lhs-in-parens
(declaration ":" "(" (identifier) @type ")")

; Return types in function declarations
(function_declaration
  ret_type: (identifier) @type)

; Map key/value type annotations  [KeyType]ValueType
(map_container
  key: (identifier) @type)
(map_container
  value: (identifier) @type)

; Array element type  []ElemType
(array_container
  value: (identifier) @type)

; Built-in primitive types
; (declaration
;   type_hint: (identifier) @type.builtin
;   (#match? @type.builtin "^(void|string|int|float|logic|char|type|agent|player|creative_device|entity|component)$"))
; (function_declaration
;   ret_type: (identifier) @type.builtin
;   (#match? @type.builtin "^(void|string|int|float|logic|char|type|agent|player|creative_device|entity|component)$"))
; (map_container
;   key: (identifier) @type.builtin
;   (#match? @type.builtin "^(void|string|int|float|logic|char|type|agent|player|creative_device|entity|component)$"))
; (map_container
;   value: (identifier) @type.builtin
;   (#match? @type.builtin "^(void|string|int|float|logic|char|type|agent|player|creative_device|entity|component)$"))
; (array_container
;   value: (identifier) @type.builtin
;   (#match? @type.builtin "^(void|string|int|float|logic|char|type|agent|player|creative_device|entity|component)$"))

; ---------------------------------------------------------------------------
; Attributes  <public>, <private>, <internal>, <computes>, <transacts>, …
; ---------------------------------------------------------------------------

(at_attributes
  "@" @attribute
  (identifier) @attribute)

(attributes
  ["<" ">"] @attribute)

(attributes
  (identifier) @attribute)

; ---------------------------------------------------------------------------
; "is:" block-assignment keyword
; ---------------------------------------------------------------------------

(is_expression
  lhs: (identifier) @constant)
(is_expression
  (is_keyword) @keyword.operator)

; "of:" operator — same group as is:
(of_expression
  "of" @keyword.operator)
(of_expression
  lhs: (identifier) @function.call)

; "at" array-access operator: Array at index
(at_expression
  "at" @keyword.operator)
(at_expression
  lhs: (identifier) @variable)
(at_expression
  rhs: (identifier) @variable)

; ---------------------------------------------------------------------------
; Type/class definition keywords — used as the RHS of := declarations
; ---------------------------------------------------------------------------

; class, enum, interface, module, struct, tuple, type  (as macro names in := rhs)
(declaration
  lhs: "("*
  lhs: (identifier) @type
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|module|struct|tuple|type)$")))

(declaration
  rhs: (macro_call
    macro: (identifier) @keyword
    (#match? @keyword "^(class|enum|interface|module|struct|tuple|type)$")))

; Supertype / interface list in arguments — class(MySupertype)
(declaration
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")
    arguments: (argument_list
      (identifier) @type)))

; Enum member declarations — bare identifiers in the body of enum:
(macro_call
  macro: (identifier) @_kw
  (#eq? @_kw "enum")
  (block
    (identifier) @constant))

; Bare expression-statement identifiers in do/then/else/block/option/defer/array bodies
(macro_call
  macro: (identifier) @_macro
  (#match? @_macro "^(do|then|else|block|option|defer|array)$")
  (block
    (identifier) @variable))

; return <identifier>
(return_expression
  (identifier) @variable)

; for Index->Item : Array — index is LHS, bound name is RHS
(thin_arrow_expression
  lhs: (identifier) @constant)
(thin_arrow_expression
  rhs: (identifier) @constant)

; General range upper/lower bound: 0..Max, 0..Max-1, Min..Max etc.
(range_expression rhs: (identifier) @variable)
(range_expression lhs: (identifier) @variable)

; for: FloorIndex := 0..LastFloorIndex — upper bound of range is a variable
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (range_expression
      rhs: (identifier) @variable)))
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (range_expression
      lhs: (range_expression
        rhs: (identifier) @variable))))

; for: Item : Collection — collection is a variable, not a type
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (identifier) @variable)))

; Names imported in using { Name } or using { Name.Sub } (non-field_expression case)
(macro_call
  macro: (identifier) @_using
  (#eq? @_using "using")
  (block (identifier) @type))

; ---------------------------------------------------------------------------
; ERROR recovery — loose tokens when the root ERROR wraps the whole file
; ---------------------------------------------------------------------------

; Function name inside ERROR: identifier immediately followed by attributes then "("
(ERROR
  (identifier) @function
  (attributes)
  "(")

; void as a standalone return type token inside ERROR
; (ERROR
;   ":"
;   (identifier) @type.builtin
;   (#eq? @type.builtin "void")
;   "=")

; Any identifier that IS a type-defining keyword, regardless of context
((identifier) @keyword
  (#match? @keyword "^(module|class|enum|interface|struct|tuple|type)$"))

; ---------------------------------------------------------------------------
; Macro keywords
; ---------------------------------------------------------------------------

; Concurrency / flow control macros
(macro_call
  macro: (identifier) @keyword
  (#match? @keyword "^\\s*(spawn|race|sync|rush|branch|block|defer|option|loop|using|map|array|profile|not|logic)$"))

; Conditional macros
(macro_call
  macro: (identifier) @keyword.conditional
  (#match? @keyword.conditional "^(if|then|else|case)$"))
(else_keyword) @keyword.conditional

; Bare identifier as the `else` branch value: `else GiantCandidates`
(else_expression
  (identifier) @variable)

; Loop macros
(macro_call
  macro: (identifier) @keyword.repeat
  (#match? @keyword.repeat "^(for|first|loop|do)$"))

; Inline "do" operator: for. Iter do Body
(do_keyword) @keyword.repeat

; Any remaining macro call gets function.macro treatment (excludes keyword macros)
(macro_call
  macro: (identifier) @function.macro
  (#not-match? @function.macro "^\\s*(spawn|race|sync|rush|branch|block|defer|option|loop|using|map|array|profile|not|logic|if|then|else|case|for|first|do|return|enum|module|class|interface|struct|tuple|type|scoped)$"))

; ---------------------------------------------------------------------------
; Statement keywords
; ---------------------------------------------------------------------------

[
  "set"
  "return"
  (continue_expression)
  (break_expression)
  (var_keyword)
] @keyword

; ---------------------------------------------------------------------------
; Operators
; ---------------------------------------------------------------------------

; Arithmetic / comparison / logic
(binary_expression
  operator: _ @operator)

(set_expression
  operator: _ @operator)

(unary_expression
  operator: _ @operator)

[
  "->"
  "=>"
  ".."
  "to"
  "where"
  ":"
  ":="
  "="
] @operator

; and/or/not/of override @operator — must come AFTER the operator patterns
[
  "and"
  "or"
  "not"
  "of"
] @keyword.operator

; ---------------------------------------------------------------------------
; Punctuation
; ---------------------------------------------------------------------------

[
  "{"
  "}"
  "("
  ")"
  "["
  "]"
  ":)"
] @punctuation.bracket

[
  ";"
  ","
  "."
  ". "
] @punctuation.delimiter

; ---------------------------------------------------------------------------
; Field access
; ---------------------------------------------------------------------------

(field_expression
  target: (identifier) @variable)
(field_expression
  field: (identifier) @variable.member)

; RHS bare identifiers (binary/unary exprs, plain args, etc.)
(binary_expression (identifier) @variable)
(do_expression rhs: (identifier) @variable)
; case arm result: Value => Identifier
(fat_arrow_expression rhs: (identifier) @variable)
(unary_expression operand: (identifier) @variable)
(postfix_expression operand: (identifier) @variable)
(postfix_expression operator: "?" @operator)
(argument_list (identifier) @variable)
(argument_list (comma_separated_group (identifier) @variable))
(comma_separated_group (identifier) @variable)
(named_argument "?" @operator)
(named_argument (identifier) @variable)
; Named argument name overrides @variable above
(named_argument
  name: (identifier) @variable.parameter)

(declaration rhs: (identifier) @variable)

; Bare identifier returned by an inline function: GetTitle() : message = MsgTitle
(function_declaration
  ["=" ":="]
  . (identifier) @variable)

; Bare identifier as expression-statement directly in a block (e.g. option result)
(block (identifier) @variable)

; RHS identifier on next line: Foo :=\n    Bar  (parsed as rhs: block (identifier))
(declaration
  rhs: (block
    (identifier) @variable))

; Class member declared as: SomeMacro. MemberName := value
; Parsed as: declaration lhs:(macro_call (block (identifier)))
(declaration
  lhs: (macro_call
    (block
      (identifier) @variable)))

; ---------------------------------------------------------------------------
; Upstream priority 200
; ---------------------------------------------------------------------------

; Method / extension function declared on a receiver:
;   (Receiver: Type).MethodName(...)
(function_declaration
  name: (field_expression
    field: (identifier) @function.method))

(function_call
  function: (field_expression
    field: (identifier) @function.method.call))

; (Obj.Method(); expr) — field_expression and argument_list as ERROR-recovery siblings
(ERROR
  (field_expression
    field: (identifier) @function.method.call)
  .
  [(argument_list) (ERROR)])

; of: method call form: Obj.Method of: ...
(of_expression
  lhs: (field_expression
    field: (identifier) @function.method.call))

; Struct constructor with qualified name: Module.TypeName{...}
; The macro is a field_expression — both module prefix and constructor name are @function.macro.
(macro_call
  macro: (field_expression
    target: (identifier) @function.macro))

(macro_call
  macro: (field_expression
    field: (identifier) @function.macro))

; Optional parametric type hint: ?castable_concrete_subtype(entity)
(declaration
  type_hint: (unary_expression
    operand: (function_call
      function: (identifier) @type)))

(declaration
  type_hint: (unary_expression
    operand: (function_call
      arguments: (argument_list
        (identifier) @type))))

; Array-of-parametric type hint: []suspendable_closure(...), []awaitable(int), etc.
(declaration
  type_hint: (array_container
    value: (function_call
      function: (identifier) @type)))

; Array of qualified type hint: []Module.type_name
(declaration
  type_hint: (array_container
    value: (field_expression
      target: (identifier) @type)))

(declaration
  type_hint: (array_container
    value: (field_expression
      field: (identifier) @type)))

; Qualified type arguments inside parametric type hints: tuple(Module.type_name)
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (field_expression
        target: (identifier) @type))))

(declaration
  type_hint: (function_call
    arguments: (argument_list
      (field_expression
        field: (identifier) @type))))

; where clause type parameters: Foo where T: type, U: type
; The lhs of each declaration is a type parameter name
(where_expression
  rhs: (declaration
    lhs: (identifier) @type))

(where_expression
  rhs: (comma_separated_group
    (declaration
      lhs: (identifier) @type)))

; Type constraint declaration: T: type — where-clause type parameter
; Matches any declaration where type_hint is the Verse "type" keyword
(declaration
  lhs: (identifier) @type
  type_hint: (identifier) @_th
  (#eq? @_th "type"))

; Qualifier keywords: (local:), (public:), (private:), (internal:), etc.
(qualifier
  (identifier) @keyword)

; Struct literal field initializer: Type. Field := Value — Field is a named field
; The dot-form macro_call is the lhs; the identifier inside its block is the field name.
(declaration
  lhs: (macro_call
    (block (identifier) @constant)))

; Anonymous parameters: :BrainrotManager.brainrot_instance (parsed as unary_expression)
(function_declaration
  (unary_expression
    operand: (identifier) @type))

(function_declaration
  (unary_expression
    operand: (field_expression
      target: (identifier) @type)))

(function_declaration
  (unary_expression
    operand: (field_expression
      field: (identifier) @type)))

; Type hint as qualified path: Bar: Module.type_name  (depth 1)
(declaration
  type_hint: (field_expression
    target: (identifier) @type))

(declaration
  type_hint: (field_expression
    field: (identifier) @type))

; Type hint as doubly-qualified path: Bar: A.B.type_name  (depth 2)
; C and D in A.B.C.D are covered by depth-1 patterns above; only A and B need new patterns.
(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (identifier) @type)))

(declaration
  type_hint: (field_expression
    target: (field_expression
      field: (identifier) @type)))

; Depth 3: A.B.C.D.type_name — A and B are new; C/D covered above.
(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        target: (identifier) @type))))

(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        field: (identifier) @type))))

; Depth 4: A.B.C.D.E.type_name — A and B are new; C/D/E covered above.
(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        target: (field_expression
          target: (identifier) @type)))))

(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        target: (field_expression
          field: (identifier) @type)))))

; Depth 5: A.B.C.D.E.F.type_name — A and B are new; C/D/E/F covered above.
(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        target: (field_expression
          target: (field_expression
            target: (identifier) @type))))))

(declaration
  type_hint: (field_expression
    target: (field_expression
      target: (field_expression
        target: (field_expression
          target: (field_expression
            field: (identifier) @type))))))

; Parametric return types: F() : resources(resource_type)
(function_declaration
  ret_type: (function_call
    function: (identifier) @type))

(function_declaration
  ret_type: (function_call
    arguments: (argument_list
      (identifier) @type)))

; Nested parametric types in ret_type args: tuple(A, resources(B))
(function_declaration
  ret_type: (function_call
    arguments: (argument_list
      (function_call
        function: (identifier) @type))))

(function_declaration
  ret_type: (function_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (identifier) @type)))))

; Optional / failure-check type  ?SomeType
(unary_expression
  operator: "?"
  operand: (identifier) @type)

; Type-check unary   :SomeType
(unary_expression
  operator: ":"
  operand: (identifier) @type)

(at_attributes
  "@" @attribute
  (macro_call
    macro: (identifier) @attribute))

; Type arguments in @editable_number(int), @editable_text(string), etc.
(at_attributes
  (macro_call
    arguments: (argument_list
      (identifier) @type)))

; "Name<attrs> := class/module/etc." inside root ERROR (no anchors — attributes may intervene)
(ERROR
  (identifier) @type
  .
  (attributes)
  .
  ":="
  .
  (identifier) @keyword
  (#match? @keyword "^(module|class|enum|interface|struct|tuple|type)$"))

; Without attributes
(ERROR
  (identifier) @type
  .
  ":="
  .
  (identifier) @keyword
  (#match? @keyword "^(module|class|enum|interface|struct|tuple|type)$"))

; class(plugin) in ERROR context: class/enum/interface/struct identifier followed by argument_list
(ERROR
  (identifier) @_kw
  (#match? @_kw "^(class|enum|interface|struct)$")
  (argument_list
    (identifier) @type))

; Any identifier that IS a macro keyword, regardless of context (fires in ERROR recovery
; where the macro_call wrapper is absent; overridden by specific macro_call patterns below)
((identifier) @keyword
  (#match? @keyword "^(spawn|race|sync|rush|branch|block|defer|option|loop|using|map|array|profile|not|logic)$"))

((identifier) @keyword.conditional
  (#match? @keyword.conditional "^(if|then|else|case)$"))

((identifier) @keyword.repeat
  (#match? @keyword.repeat "^(for|first|loop|do)$"))

; Same patterns for when the keyword is an ERROR leaf node (e.g. `then Expr` without dot)
((ERROR) @keyword
  (#match? @keyword "^(spawn|race|sync|rush|branch|block|defer|option|loop|using|map|array|profile|not|logic)$"))

((ERROR) @keyword.conditional
  (#match? @keyword.conditional "^(if|then|else|case)$"))

((ERROR) @keyword.repeat
  (#match? @keyword.repeat "^(for|first|loop|do)$"))

; Inline "then" operator: if. cond then expr — 'then' is a binary operator token
(binary_expression
  operator: "then" @keyword.conditional)

; Inline "else" operator: ... then expr else expr — else_keyword used as binary operator
(binary_expression
  operator: (else_keyword) @keyword.conditional)

; Inline else without dot/block: "else Print("F")" in error-recovery context.
; else_keyword is a sibling of a bare identifier inside an ERROR node.
; Treat the immediately-following identifier as a function call.
(ERROR
  (else_keyword)
  .
  (identifier) @function.call)

; Optional type hint override: Foo : ?type — must come after @variable patterns
(declaration
  type_hint: (unary_expression
    operand: (identifier) @type))

; Optional qualified type hint: Foo : ?Module.type_name
(declaration
  type_hint: (unary_expression
    operand: (field_expression
      target: (identifier) @type)))

(declaration
  type_hint: (unary_expression
    operand: (field_expression
      field: (identifier) @type)))

; Optional doubly-qualified type hint: Foo : ?A.B.type_name
(declaration
  type_hint: (unary_expression
    operand: (field_expression
      target: (field_expression
        target: (identifier) @type))))

(declaration
  type_hint: (unary_expression
    operand: (field_expression
      target: (field_expression
        field: (identifier) @type))))

; Optional return type: F() : ?type
(function_declaration
  ret_type: (unary_expression
    operand: (identifier) @type))

; Type arguments inside parametric type hints — overrides @variable above
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (identifier) @type)))

; Nested type args: event(tuple(T, U)) — depth-2 function_call inside type_hint
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (identifier) @type)))))

; Depth-2 function name inside type_hint: event(signalable(...))
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (function_call
        function: (identifier) @type))))

; Depth-3 function name inside type_hint: event(tuple(...signalable(...)))
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (function_call
            function: (identifier) @type))))))

; Depth-3 identifier args inside type_hint: event(tuple(signalable(T)))
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (function_call
            arguments: (argument_list
              (identifier) @type)))))))

; Depth-4 function name inside type_hint: event(tuple(...signalable(tuple())))
(declaration
  type_hint: (function_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (function_call
            arguments: (argument_list
              (function_call
                function: (identifier) @type))))))))

; Type constructor rhs: X := event(tuple(T, U)){} — any parametric type call
(declaration
  rhs: (block
    (macro_call
      arguments: (argument_list
        (function_call
          arguments: (argument_list
            (identifier) @type))))))

(declaration
  rhs: (block
    (macro_call
      arguments: (argument_list
        (function_call
          arguments: (argument_list
            (field_expression
              target: (identifier) @type)))))))

(declaration
  rhs: (block
    (macro_call
      arguments: (argument_list
        (function_call
          arguments: (argument_list
            (field_expression
              field: (identifier) @type)))))))

; Type constructor directly on rhs (no wrapping block): X : event(T) = event(T){}
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (identifier) @type)))

(declaration
  rhs: (macro_call
    arguments: (argument_list
      (field_expression
        target: (identifier) @type))))

(declaration
  rhs: (macro_call
    arguments: (argument_list
      (field_expression
        field: (identifier) @type))))

; Optional type in rhs macro_call args: event(?Module.type_name){}
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (unary_expression
        operand: (identifier) @type))))

(declaration
  rhs: (macro_call
    arguments: (argument_list
      (unary_expression
        operand: (field_expression
          target: (identifier) @type)))))

(declaration
  rhs: (macro_call
    arguments: (argument_list
      (unary_expression
        operand: (field_expression
          field: (identifier) @type)))))

; Depth-2 function name in rhs macro_call: event(signalable(...)){ }
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (function_call
        function: (identifier) @type))))

; Depth-2 identifier args in rhs macro_call: event(tuple(T, U)){}
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (identifier) @type)))))

; Depth-3 function name in rhs macro_call: event(tuple(...signalable(...))){}
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (function_call
            function: (identifier) @type))))))

; Depth-3 identifier args in rhs macro_call: event(tuple(signalable(T))){}
(declaration
  rhs: (macro_call
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (function_call
            arguments: (argument_list
              (identifier) @type)))))))

; Standalone type constructor call: event(tuple(T, U)){} parsed outside rhs block
; (occurs in error-recovery context where the rhs block ends up empty)
(macro_call
  macro: (identifier) @_m
  (#match? @_m "^(event|option|array|map)$")
  arguments: (argument_list
    (function_call
      arguments: (argument_list
        (identifier) @type))))

(macro_call
  macro: (identifier) @_m
  (#match? @_m "^(event|option|array|map)$")
  arguments: (argument_list
    (function_call
      function: (identifier) @type)))

(macro_call
  macro: (identifier) @_m
  (#match? @_m "^(event|option|array|map)$")
  arguments: (argument_list
    (function_call
      arguments: (argument_list
        (function_call
          function: (identifier) @type)))))

(macro_call
  macro: (identifier) @_m
  (#match? @_m "^(event|option|array|map)$")
  arguments: (argument_list
    (function_call
      arguments: (argument_list
        (field_expression
          target: (identifier) @type)))))

(macro_call
  macro: (identifier) @_m
  (#match? @_m "^(event|option|array|map)$")
  arguments: (argument_list
    (function_call
      arguments: (argument_list
        (field_expression
          field: (identifier) @type)))))

; Type arguments inside array-of-tuple type hints: []tuple(A, B)
(declaration
  type_hint: (array_container
    value: (function_call
      arguments: (argument_list
        (identifier) @type))))

; Supertype / interface in class(MySupertype) — must be LAST to override @variable
(declaration
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")
    arguments: (argument_list
      (identifier) @type)))

; Parametric supertype: class(awaitable(T)), class(suspendable_closure(T)), etc.
(declaration
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")
    arguments: (argument_list
      (function_call
        function: (identifier) @type))))

(declaration
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")
    arguments: (argument_list
      (function_call
        arguments: (argument_list
          (identifier) @type)))))

; Type alias with tuple rhs: Foo<public> := tuple(A, B)
; tuple is a language keyword, so matching on it is appropriate
(declaration
  lhs: (identifier) @type
  rhs: (function_call
    function: (identifier) @_fn
    (#eq? @_fn "tuple")))

(declaration
  rhs: (function_call
    function: (identifier) @_fn
    (#eq? @_fn "tuple")
    arguments: (argument_list
      (identifier) @type)))

; Same but indented block form: Foo :=\n    tuple(A, B)
(declaration
  lhs: (identifier) @type
  rhs: (block
    (function_call
      function: (identifier) @_fn
      (#eq? @_fn "tuple"))))

(declaration
  rhs: (block
    (function_call
      function: (identifier) @_fn
      (#eq? @_fn "tuple")
      arguments: (argument_list
        (identifier) @type))))

; Parametric class declaration: resources<public>(resource_type: type) := class:
; The function_call on lhs is the class name + type params
(declaration
  lhs: (function_call
    function: (identifier) @type)
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")))

; Type parameters in parametric class: (resource_type: type) — lhs is a type param name
(declaration
  lhs: (function_call
    arguments: (argument_list
      (declaration
        lhs: (identifier) @type)))
  rhs: (macro_call
    macro: (identifier) @_kw
    (#match? @_kw "^(class|enum|interface|struct)$")))

; Type alias declaration: closure<public>() := closure(tuple(), void)
; When lhs is a function_call, the whole declaration is a type alias
(declaration
  lhs: (function_call
    function: (identifier) @type)
  rhs: (function_call))

(declaration
  lhs: (function_call)
  rhs: (function_call
    function: (identifier) @type))

(declaration
  lhs: (function_call)
  rhs: (function_call
    arguments: (argument_list
      (identifier) @type)))

; ---------------------------------------------------------------------------
; Upstream priority 201
; ---------------------------------------------------------------------------

; Type hints in declarations — priority 201 beats keyword captures (200) for names like `logic`
(declaration
  type_hint: (identifier) @type)

; Parenthesized type hint: Foo : (some_type) = ...
(declaration
  type_hint: (sequence_expression
    (identifier) @type))

; Inline `for. X : Container do Body`: the space-form `do` merges into the
; type_hint, so the loop container is the do_expression's lhs. Highlight it.
(declaration
  type_hint: (do_expression
    lhs: (identifier) @type))

(declaration
  type_hint: (do_expression
    lhs: (field_expression
      target: (identifier) @type)))

; macro name inside attributes (e.g. scoped in <scoped{T}>)
(attributes
  (macro_call
    macro: (identifier) @attribute))

; ---------------------------------------------------------------------------
; Upstream priority 250
; ---------------------------------------------------------------------------

; for: / do: blocks collapse in ERROR context: the for: block becomes empty
; and the binding declaration (SlotItem : SomeCollection) ends up as a sibling
; in the parent block. The type_hint identifier fires @type from the generic
; rule. Override with @variable when the type_hint starts with an uppercase
; letter AND the declaration has no rhs — in Verse, for-loop bindings have no
; rhs, while variable declarations with PascalCase types always have one.
(block
  (declaration
    lhs: _
    type_hint: (identifier) @variable
    !rhs
    (#match? @variable "^[A-Z]")))

; Uppercase container in inline `for. X : Container do Body` (do merged into type_hint).
(declaration
  type_hint: (do_expression
    lhs: (identifier) @variable
    (#match? @variable "^[A-Z]")))

(declaration
  type_hint: (do_expression
    lhs: (field_expression
      target: (identifier) @variable
      (#match? @variable "^[A-Z]"))))

; ---------------------------------------------------------------------------
; Upstream priority 300
; ---------------------------------------------------------------------------

; for: Index->Item : Collection — collection in thin-arrow form
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (thin_arrow_expression
      rhs: (declaration
        type_hint: (identifier) @variable))))

(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (thin_arrow_expression
      rhs: (declaration
        type_hint: (field_expression
          target: (identifier) @variable)))))

(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (thin_arrow_expression
      rhs: (declaration
        type_hint: (field_expression
          field: (identifier) @variable.member)))))

; for: Item : Module.Collection — qualified collection, neither part is a type
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (field_expression
        target: (identifier) @variable))))

(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (field_expression
        field: (identifier) @variable.member))))

; for: Item : A.B.C — deeper qualified collection path, still variables
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (field_expression
        target: (field_expression
          target: (identifier) @variable)))))

(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (field_expression
        target: (field_expression
          field: (identifier) @variable.member)))))

(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  (block
    (declaration
      type_hint: (field_expression
        field: (identifier) @variable.member))))

; for: multi-binding in ERROR node context (where declarations land inside an ERROR node,
; not a block). Pattern 1: first binding — immediately after empty for: block.
; Pattern 2: last binding — immediately before do: macro_call.
; Each has an (identifier) variant and a (field_expression) variant for qualified collections.
(ERROR
  (macro_call
    macro: (identifier) @_for
    (#match? @_for "^(for|first)$")
    (block))
  .
  (declaration
    type_hint: (identifier) @variable))

(ERROR
  (macro_call
    macro: (identifier) @_for
    (#match? @_for "^(for|first)$")
    (block))
  .
  (declaration
    type_hint: (field_expression
      target: (identifier) @variable)))

(ERROR
  (macro_call
    macro: (identifier) @_for
    (#match? @_for "^(for|first)$")
    (block))
  .
  (declaration
    type_hint: (field_expression
      field: (identifier) @variable.member)))

(ERROR
  (declaration
    type_hint: (identifier) @variable)
  .
  (macro_call
    macro: (identifier) @_do
    (#eq? @_do "do")))

(ERROR
  (declaration
    type_hint: (field_expression
      target: (identifier) @variable))
  .
  (macro_call
    macro: (identifier) @_do
    (#eq? @_do "do")))

(ERROR
  (declaration
    type_hint: (field_expression
      field: (identifier) @variable.member))
  .
  (macro_call
    macro: (identifier) @_do
    (#eq? @_do "do")))

; case (State): in ERROR context — bare case identifier + argument_list sibling.
; Override any spurious @type with @variable at higher priority.
(ERROR
  (identifier) @_case
  .
  (argument_list
    (identifier) @variable)
  (#eq? @_case "case"))

; ---------------------------------------------------------------------------
; Tenmoku additions
; ---------------------------------------------------------------------------

; The braces of an interpolation: "Score: {Score}"
(string_template
  ["{" "}"] @punctuation.special)

; Enum members, indented (enum: A) or braced (enum{ A, B })
(macro_call
  macro: (identifier) @_kw
  (#eq? @_kw "enum")
  (block
    (identifier) @constant))
(macro_call
  macro: (identifier) @_kw
  (#eq? @_kw "enum")
  (block
    (comma_separated_group
      (identifier) @constant)))

; for (Item : Items, …): Items is a collection, not a type
(macro_call
  macro: (identifier) @_for
  (#match? @_for "^(for|first)$")
  arguments: (argument_list
    (declaration
      type_hint: (identifier) @variable)))
