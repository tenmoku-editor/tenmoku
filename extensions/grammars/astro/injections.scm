; From tree-sitter-astro at 213f6e6973d9b456c6e50e86f19f66877e7ef0ee,
; https://github.com/virchau13/tree-sitter-astro, path queries/injections.scm,
; license MIT. Changes: drops the injection of `<style lang="scss">` (no SCSS
; grammar here) and injects every `<style>` as CSS instead, as
; tree-sitter-html 0.23.2's queries/injections.scm (MIT) does; a `<script>`
; stays TypeScript, which Astro compiles scripts as.

; The frontmatter between the `---` fences.
(frontmatter
  (frontmatter_js_block) @injection.content
  (#set! injection.language "typescript"))

; `attr={expression}` and `{...spread}`.
(attribute_interpolation
  (attribute_js_expr) @injection.content
  (#set! injection.language "typescript"))

; The expression text of `{...}` among elements.
(html_interpolation
  (permissible_text) @injection.content
  (#set! injection.language "typescript"))

(script_element
  (raw_text) @injection.content
  (#set! injection.language "typescript"))

(style_element
  (raw_text) @injection.content
  (#set! injection.language "css"))

; Ours (T810): the template islands, shaded among the component's HTML
; (`@template.island`, which injecting ignores): the frontmatter with its
; fences, `attr={...}`, and of a `{...}` among elements its braces and
; expression text but not the elements it holds, which are markup (and may
; hold islands of their own); and the code of <script> and <style>, shaded
; as a plain HTML file's are.
(frontmatter) @template.island
(attribute_interpolation) @template.island
(html_interpolation
  [
    "{"
    "}"
    (permissible_text)
  ] @template.island)
(script_element
  (raw_text) @template.island)
(style_element
  (raw_text) @template.island)
