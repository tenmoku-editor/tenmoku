---
task_uid: "01m8ts92y787yhg89hyyvrjkc5"
task: "T508"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-syntax test thymeleaf_highlights passes: th:/data-th- attribute names and xmlns:th get the new capture and their values string.special; th:block tags get the capture; class/href keep attribute and string; script and style contents still highlight as JavaScript and CSS; the inline [[...]] text is unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-syntax/tests/golden/html.html.golden is byte-identical and cargo nextest run -p fe-syntax passes; the goldens of wasm grammars that inject html still match under scripts/build-grammar-wasm.sh"
    required: true
    manual: false
  - id: "C3"
    text: "html.scm's header names its capture choice and the gaps (inline [[...]]/[(...)] expressions, expression insides, no template-island shading and why); no language id, extension, icon or registry change"
    required: true
    manual: false
---

# Thymeleaf in HTML: th:* and data-th-* attributes, their expression values and th: elements coloured by a highlight layer over the built-in HTML grammar (Mac T2278)

# Thymeleaf in HTML: th:* attributes, their expression values and th: elements coloured by a highlight layer over the built-in HTML grammar

User request (grammar gap study, 2026-12-01: Thymeleaf is first-class in
JetBrains IntelliJ IDEA). Thymeleaf templates are plain HTML files (`.html`,
usually under `src/main/resources/templates/`) whose dialect lives in
attributes (`th:text="${user.name}"`, `data-th-each="…"`), in `th:block`
elements, and in inline expressions in text (`[[${x}]]`, `[(${x})]`). There
is no Thymeleaf tree-sitter grammar anywhere and no extension to claim, so
this is not a new language: it is a few highlight patterns added to the
built-in HTML language, which apply wherever HTML is highlighted (`.html`
files and HTML injected into Vue, Angular, ERB and the rest). `th:`
attributes don't occur in other HTML, so ordinary pages don't change.

## How

- HTML is a built-in (`crates/fe-syntax/src/language.rs`, the `html` Def):
  its highlights are `tree_sitter_html::HIGHLIGHTS_QUERY` alone, with
  `earlier_patterns_win: false`. Add our own file after the crate's, as the
  `xml` Def does with `queries/xml.scm`: a new
  `crates/fe-syntax/queries/html.scm` (header: "Ours. After the crate's query,
  so this wins on the same node."), and list it in the Def's `highlights`.
- Patterns (tree-sitter-html 0.23.2 node names; check `node-types.json` in
  the crate):
  - `(attribute (attribute_name) @keyword …)` for names matching
    `^(th:|data-th-)` (Thymeleaf's processor attributes) and `xmlns:th`;
    pick the capture so it is drawn unlike an ordinary `@attribute` in the
    bundled themes (a `@keyword` sub-name or `@attribute.builtin`, from
    `crates/fe-syntax/src/highlight.rs` `NAMES`/`ALIASES`; say which in the
    header).
  - Their values: `(attribute (attribute_name) @_name (quoted_attribute_value (attribute_value) @string.special) (#match? @_name "^(th:|data-th-)"))`,
    so Standard Expressions (`${…}`, `*{…}`, `#{…}`, `@{…}`, `~{…}`) read as
    embedded code rather than plain strings.
  - `th:block` and any `th:` element: `(tag_name) @keyword` (same capture as
    the attributes) when it matches `^th:`, in start, end and self-closing
    tags.
- Not done, stated in `html.scm`'s header and the close-out:
  - Inline expressions in text (`[[…]]`, `[(…)]`): tree-sitter-html's `text`
    node is one token, so a query can only colour the whole text run, and
    there is no grammar to inject. A follow-up would need a patched HTML
    grammar or a small expression grammar.
  - The expressions' insides (SpEL/OGNL) stay one colour: no permissive
    grammar exists for them.
  - Shading th: values as template islands (T2203's `@template.island`):
    T2203 turns off shading of a language's injected layers once its
    injections query has any island capture, which for HTML would stop
    shading every page's `<script>` and `<style>`. So this card uses no
    island capture and doesn't depend on T2203/T2205; neither shares a file
    with it.
- No new language id, no extension or file name claim, no icon, no registry
  entry.

## Tests (new files)

- `crates/fe-syntax/tests/fixtures/thymeleaf.html`: a small Thymeleaf page
  written for this test: `<html xmlns:th="http://www.thymeleaf.org">`,
  `th:text`, `th:utext`, `th:each="item : ${items}"`, `th:if`/`th:unless`,
  `th:href="@{/orders/{id}(id=${o.id})}"`, `th:fragment`/`th:replace="~{…}"`,
  `th:object`/`*{field}`, `#{msg.key}`, `data-th-text`, a `<th:block>`, an
  inline `[[${x}]]` in text, plus plain `class`/`href` attributes and a
  `<script>` and `<style>`.
- `crates/fe-syntax/tests/thymeleaf_highlights.rs` (the highlight-span
  pattern of `tests/c_printf_highlights.rs`): every `th:`/`data-th-`
  attribute name and `xmlns:th` gets the new capture and its value
  `string.special`; `th:block` tags get the capture; `class`, `href` and
  their values keep `attribute` and `string`; the `<script>` and `<style>`
  contents still highlight as JavaScript and CSS; the inline `[[${x}]]` text
  is unchanged from plain HTML.

## Checks

```sh
cargo nextest run -p fe-syntax --test thymeleaf_highlights
cargo nextest run -p fe-syntax          # includes the html golden, which must not change
```

`crates/fe-syntax/tests/golden/html.html.golden` must be byte-identical (its
sample has no `th:`). Goldens of wasm grammars that inject HTML (`rg -l
'"html"' extensions/grammars/*/injections.scm`) must still match: run
`scripts/build-grammar-wasm.sh` for those languages.

## Implementation notes

- `crates/fe-syntax/queries/html.scm` is added to the `html` Def after the
  crate's query, as the `xml` Def does with `xml.scm`. Names use `@keyword`
  (`@attribute.builtin` would resolve to `attribute` and draw the same).
- Unquoted `th:` values are `string.special` too.
- Not done: inline `[[…]]`/`[(…)]` expressions, expression insides and
  template-island shading (reasons in `html.scm`'s header).
- The test's `spans` helper follows `tests/c_printf_highlights.rs`.
- Checked: `cargo nextest run -p fe-syntax` (html golden unchanged), and
  `scripts/build-grammar-wasm.sh` for angular astro blade dot ejs erb
  handlebars haskell heex jinja liquid perl razor svelte twig vue.
