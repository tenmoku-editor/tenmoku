; From tree-sitter-razor at d4664e409caaea12f73c9525484e3cf88b1cf718,
; https://github.com/tris203/tree-sitter-razor, path queries/injections.scm,
; license MIT. Changes: drops the injection of `@* *@` and `<!-- -->`
; comments into a `comment` language, which fe-syntax doesn't have. Each
; element's markup is HTML, combined with its sibling elements: an element
; inside a C# block has that block as its parent, so each block's markup is
; an HTML layer of its own, and the Razor and nested elements within an
; element are left out of its layer.

((element) @injection.content
  (#set! injection.language "html")
  (#set! injection.combined))

; Ours (T810): Razor's own code, the template islands shaded among its HTML
; (`@template.island`, which injecting ignores): directives, @expressions,
; @( ), @* *@ comments, and @code and @functions blocks, which are C#, whole.
; Of a control-flow block (@if, @foreach, @switch, ...) or a @{ } block,
; everything but the markup in its body: its keywords, condition, braces and
; C# statements, each a child of the block. Not the block whole less its
; elements, as an island inside an element in the body (@item.Name in a
; <td>) would go with the element. @@ and @: lines are the HTML's: they print
; text.
[
  (razor_page_directive)
  (razor_model_directive)
  (razor_using_directive)
  (razor_inject_directive)
  (razor_addtaghelper_directive)
  (razor_removetaghelper_directive)
  (razor_taghelperprefix_directive)
  (razor_attribute_directive)
  (razor_implements_directive)
  (razor_inherits_directive)
  (razor_layout_directive)
  (razor_namespace_directive)
  (razor_preservewhitespace_directive)
  (razor_rendermode_directive)
  (razor_typeparam_directive)
  (razor_implicit_expression)
  (razor_explicit_expression)
  (razor_comment)
] @template.island

((razor_block
  "at_block" @_keyword) @template.island
  (#any-of? @_keyword "code" "functions"))

(razor_block
  [
    "at_block" "{" "}" (declaration) (statement) (comment)
  ] @template.island)
(razor_if
  [
    "at_if" "{" "}" (comment) (razor_condition) (statement)
  ] @template.island)
(razor_else_if
  [
    "else" "if" "{" "}" (comment) (razor_condition) (statement)
  ] @template.island)
(razor_else
  [
    "else" "{" "}" (comment) (statement)
  ] @template.island)
(razor_for
  [
    "(" ")" ";" "at_for" "{" "}" (comment) (expression) (statement)
    (variable_declaration)
  ] @template.island)
(razor_foreach
  [
    "(" ")" "at_foreach" "in" "{" "}" (comment) (expression) (identifier)
    (statement) (tuple_pattern) (type)
  ] @template.island)
(razor_while
  [
    "at_while" "{" "}" (comment) (razor_condition) (statement)
  ] @template.island)
(razor_do_while
  [
    ";" "at_do" "while" "{" "}" (comment) (razor_condition) (statement)
  ] @template.island)
(razor_switch
  [
    "at_switch" "{" "}" (razor_condition) (comment)
  ] @template.island)
(razor_switch_case
  [
    ":" "break;" "case" (comment) (razor_case_condition) (statement)
  ] @template.island)
(razor_switch_default
  [
    ":" "break;" "default" (comment) (statement)
  ] @template.island)
(razor_try
  [
    "at_try" "{" "}" (comment) (statement)
  ] @template.island)
(razor_catch
  [
    "catch" "{" "}" (catch_declaration) (catch_filter_clause) (comment)
    (statement)
  ] @template.island)
(razor_finally
  [
    "finally" "{" "}" (comment) (statement)
  ] @template.island)
(razor_lock
  [
    "(" ")" "at_lock" "{" "}" (comment) (expression) (statement)
  ] @template.island)
(razor_compound_using
  [
    "(" ")" "at_using" "{" "}" (comment) (expression) (statement)
    (variable_declaration)
  ] @template.island)
(razor_section
  [
    "at_section" "{" "}" (comment) (identifier) (statement)
  ] @template.island)
