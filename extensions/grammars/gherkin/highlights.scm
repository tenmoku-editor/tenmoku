; Adapted from tree-sitter-gherkin at 6bd665dd7d4159c63c0b7a9f69d784f3315328c1,
; https://github.com/binhtddev/tree-sitter-gherkin, path
; queries/gherkin/highlights.scm, license MIT. Later patterns win here.
; Changes: every step keyword is @keyword, where upstream colours And and But
; by the Given, When or Then they follow; tags are @attribute; an Examples
; table's header cells are @constant, as the <parameters> they name are.
; Added: titles, descriptions, table cells, and "#" inside a line or doc string.

; "# language: fr"
(language) @comment
(language
  "language" @property)
(language_name) @string.special

; "Feature:" and the other section keywords
[
  (background_kw)
  (examples_kw)
  (feature_kw)
  (rule_kw)
  (scenario_kw)
  (scenario_outline_kw)
] @keyword

; Steps
[
  (given_kw)
  (when_kw)
  (then_kw)
  (and_kw)
  (but_kw)
  "* "
] @keyword

":" @punctuation.delimiter

; Titles, and the free text under them
(feature_line
  (context) @markup.heading)
(rule_line
  (context) @markup.heading)
(background_line
  (context) @markup.heading)
(scenario_line
  (context) @markup.heading)
(scenario_outline_line
  (context) @markup.heading)
(examples_line
  (context) @markup.heading)
(description) @comment.documentation

(tag) @attribute
; A scenario outline's <parameters>, in steps and titles alike, and the Examples
; header cells below that name them. Not @variable.parameter: rainbow variables
; would draw "<tier>" and its column "tier" as two names, in pale colours.
(step_param) @constant

; Tables
"|" @punctuation.delimiter
(table_cell) @string
(table_head_row
  (table_col
    (table_cell) @constant))

; Doc strings
(doc_string) @string
(media_type) @label

(comment) @comment

; Gherkin's comments are whole lines. The grammar also takes a "#" that starts
; a word inside a line ("Given issue #12 is fixed") as one. @embedded is drawn
; as plain text.
(feature_line
  (comment) @markup.heading)
(rule_line
  (comment) @markup.heading)
(background_line
  (comment) @markup.heading)
(scenario_line
  (comment) @markup.heading)
(scenario_outline_line
  (comment) @markup.heading)
(examples_line
  (comment) @markup.heading)
(given_line
  (comment) @embedded)
(when_line
  (comment) @embedded)
(then_line
  (comment) @embedded)
(and_line
  (comment) @embedded)
(but_line
  (comment) @embedded)
(asterisk_line
  (comment) @embedded)
(table_row
  (comment) @embedded)
(doc_string
  (comment) @string)
