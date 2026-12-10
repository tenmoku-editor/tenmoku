; Adapted from two queries for tree-sitter-pug
; (https://github.com/zealot128/tree-sitter-pug):
; - the grammar's own queries/highlights.scm at
;   13e9195370172c86a8b88184cc358b23b677cc46, license MIT (LICENSE);
; - nvim-treesitter's runtime/queries/pug/highlights.scm at
;   915f2bd3d4e2a33704bfc476b5137e9befa82f3d, license Apache-2.0
;   (LICENSE-APACHE), which this file follows where the two differ.
;
; Changes:
; - Tag names are @tag. Both sources then recolour a list of HTML tag names
;   as @constant.builtin with #any-of?; that pattern is dropped, so every
;   tag, HTML's or a custom element's, is @tag.
; - `(content) @none` is dropped: text stays uncaptured, so plain.
; - A class (`.lead`) is @property, as a CSS grammar's class selector is
;   here, not @type: a tag and its class touch, and the themes draw @tag
;   and @type alike.
; - @spell is dropped; @string.special.path is @string.special; the Vue
;   attribute pattern's regular expression has `@` where nvim-treesitter's
;   has `\\@`, the same character unescaped.
; - From upstream (not in nvim-treesitter): every (keyword) as @keyword
;   first, so `when`, `default` and the like are coloured, the
;   `#match?` on Angular's attribute names (`[x]`, `(x)`, `*x`) as @keyword,
;   and ":", "{{", "}}" as punctuation.
; - Ours: an attribute's name (anywhere, not only on a tag) is @attribute,
;   its modifiers (`@click.prevent`) too; an `else` under `each` is
;   @keyword.conditional; `script.` is @tag; the `/` of `img/` is
;   punctuation.
; Later patterns win.
;
; Known limits of tree-sitter-pug at that commit, which this extension
; inherits (a grammar swap should re-check each). Found by adding each form
; to test/sample.pug: the tree then holds an ERROR or MISSING node, or parses
; it as something else, so the forms are kept out of the sample.
; - `&attributes(obj)`: the grammar has no rule for it; after a tag or a
;   mixin call it is an ERROR (with a space before it, it is the tag's text).
; - A mixin's bare `block`: `block` always takes a name, so it is a MISSING
;   block_name, or takes the next line's tag name as its name.
; - `!{x}` and `#[em inline]`: no rule; they are the text they sit in, so
;   plain, with no ERROR.
; - An attribute value with operators or spaces, `href="/x" + id`, is an
;   ERROR; a variable, a call, an array, an object, a template string or a
;   ternary is JavaScript. A ternary value is one token, matched up to the
;   next `?` anywhere in the file, so a `?` after a variable value (in a
;   ternary, or in text) swallows everything between them.
; - A mixin call (`+card()`) is only a top-level node, and has no block:
;   indented under a tag it is an ERROR, and lines indented under it are
;   parsed as top-level ones.

(keyword) @keyword

(comment) @comment

(tag_name) @tag

(id) @constant

(class) @property

(doctype) @keyword.directive

(attribute_name) @attribute

(attribute_modifier) @attribute

(tag
  (attributes
    (attribute
      (attribute_name) @tag.attribute
      "=" @operator)))

; Angular's [input], (output), [(both)] and *directive.
((attribute_name) @keyword
  (#match? @keyword "^(\\(.*\\)|\\[.*\\]|\\*.*)$"))

; Vue's :prop, v-bind, v-if and @event.
((tag
  (attributes
    (attribute
      (attribute_name) @keyword)))
  (#match? @keyword "^(:|v-bind|v-|@)"))

(quoted_attribute_value) @string

(include
  (keyword) @keyword.import)

(extends
  (keyword) @keyword.import)

(filename) @string.special

(block_definition
  (keyword) @keyword)

(block_append
  (keyword)+ @keyword)

(block_prepend
  (keyword)+ @keyword)

(block_name) @module

(conditional
  (keyword) @keyword.conditional)

(case
  (keyword) @keyword.conditional
  (when
    (keyword) @keyword.conditional)+)

(each
  (keyword) @keyword.repeat)

(each
  (else
    (keyword) @keyword.conditional))

(while
  (keyword) @keyword.repeat)

(mixin_use
  "+" @punctuation.delimiter
  (mixin_name) @function.call)

(mixin_definition
  (keyword) @keyword.function
  (mixin_name) @function)

(mixin_attributes
  (attribute_name) @variable.parameter)

(filter
  ":" @punctuation.delimiter
  (filter_name) @function.method.call)

(filter
  (attributes
    (attribute
      (attribute_name) @variable.parameter)))

(script_block
  "script." @tag)

(self_close_slash) @punctuation.delimiter

[
  "("
  ")"
  "#{"
  "}"
  "{{"
  "}}"
] @punctuation.bracket

[
  ","
  "."
  "|"
  ":"
] @punctuation.delimiter

(buffered_code
  "=" @punctuation.delimiter)

(unbuffered_code
  "-" @punctuation.delimiter)

(unescaped_buffered_code
  "!=" @punctuation.delimiter)
