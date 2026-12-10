; Ours. After the crate's query, so this wins on the same node.
;
; Thymeleaf, whose templates are plain HTML files: its processor attributes
; (`th:*`, `data-th-*`), the `xmlns:th` declaration and `th:` elements such as
; `th:block` are @keyword, which themes draw unlike an ordinary @attribute or
; @tag. The attributes' values are @string.special, so their Standard
; Expressions (`${…}`, `*{…}`, `#{…}`, `@{…}`, `~{…}`) read as embedded code.
;
; Not done:
; - Inline expressions in text (`[[…]]`, `[(…)]`): the grammar's `text` node is
;   one token, so a query could only colour the whole run, and there is no
;   grammar to inject. That needs a patched HTML grammar or an expression one.
; - The expressions' insides (SpEL/OGNL) are one colour: there is no
;   permissively licensed grammar for them.
; - No template-island shading of the values: any island capture in a
;   language's injections stops the shading of its injected layers, which here
;   would be every page's `<script>` and `<style>`.

((attribute_name) @keyword
  (#match? @keyword "^(th:|data-th-|xmlns:th$)"))

(attribute
  (attribute_name) @_name
  [
    (attribute_value) @string.special
    (quoted_attribute_value (attribute_value) @string.special)
  ]
  (#match? @_name "^(th:|data-th-|xmlns:th$)"))

((tag_name) @keyword
  (#match? @keyword "^th:"))
