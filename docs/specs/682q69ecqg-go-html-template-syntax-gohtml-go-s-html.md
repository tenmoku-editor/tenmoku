---
task_uid: "01m9g548jcg53a40682q69ecqg"
task: "T2473"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "extensions/grammars/gohtml/ holds the file set every_extension_is_well_formed requires; its grammar-source.toml pins the same repository and rev as extensions/grammars/gotmpl and its extension.toml names wasm tree-sitter-gotmpl.wasm, language gohtml, extensions gohtml and go.html (and html.tmpl unless the notes say why not)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/build-grammar-wasm.sh gohtml passes and wasm_parity's ignored every_extension_highlights_its_sample passes for gohtml: test/sample.gohtml.golden colours the HTML tags, attributes and text between actions as HTML, and the {{ }} delimiters, keywords (if, range, with, define, template, block, end), fields, variables, pipelines, strings and comments as Go template"
    required: true
    manual: false
  - id: "C3"
    text: "A file named page.gohtml opens as gohtml; one named page.tmpl still opens as gotmpl with no HTML injection"
    required: true
    manual: false
  - id: "C4"
    text: "kiln-ui tinted_grammar_icons tests pass with a gohtml row; THIRD_PARTY.md has a gohtml row"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-syntax -p fastedit -p kiln-ui passes"
    required: true
    manual: false
---

# Go HTML template syntax (gohtml): Go's html/template files highlight their HTML between actions, sharing the gotmpl grammar as ERB and EJS share theirs

## Why (USER, 12-10)

Go's `html/template` files are HTML with `{{ }}` actions, usually saved as plain `.html` (also `.gohtml`, `.html.tmpl`). Today `extensions/grammars/gotmpl` colours the actions but its `injections.scm` injects nothing, so the HTML between actions is plain text. This card adds a second language, `gohtml` ("Go HTML template"), whose text between actions is HTML. A follow-up card (depends on this one) sniffs Go templates in plain `.html`; until then a project maps its files with `files.associations`, e.g. `"templates/**/*.html": "gohtml"`.

## Precedent

ERB and EJS (36012f7d1): two grammar directories sharing tree-sitter-embedded-template, one wasm module, each with its own `injections.scm`; `wasm_parity.rs` checks both pin the same source. Twig's `injections.scm` (`extensions/grammars/twig/injections.scm`) is the closest query shape: the template's text injected as `html` combined, its actions marked `@template.island`, its text `@template.text`.

## Change

- New `extensions/grammars/gohtml/`: `extension.toml` (id `tenmoku.grammar_gohtml`, name "Go HTML template syntax", language `gohtml`, `wasm = "tree-sitter-gotmpl.wasm"`, extensions `gohtml`, `html.tmpl`, `go.html`; `block_comment = ["{{/*", "*/}}"]`; packs `["web"]`), `grammar-source.toml` pinning the same repository and rev as `extensions/grammars/gotmpl/grammar-source.toml` (with a comment that the two share the source, as ERB/EJS do), `LICENSE`, `highlights.scm` (gotmpl's, with the same header crediting its source), `injections.scm` (Twig-shaped: the grammar's text node injected as `html` combined; actions and comments `@template.island`; text `@template.text`; read node names from the pinned grammar's node-types.json), and `test/sample.gohtml` + `test/sample.gohtml.golden`.
- `gotmpl` keeps `.gotmpl` and `.tmpl` (Go text templates: YAML, emails, config) and its comment-only injections.
- If the compound extension `html.tmpl` does not resolve ahead of `tmpl` in `language_name_for_path`, say so in Implementation notes and drop it from the list rather than widen scope.
- `THIRD_PARTY.md`: a `gohtml` row like gotmpl's, noting the shared module.
- File icons: a `gohtml` row in `kiln/crates/kiln-ui/src/file_icons_tinted.rs` (Icon::Braces, WEB, as gotmpl) and in `kiln/crates/kiln-ui/src/tests/tinted_grammar_icons.rs`'s tables.
- `crates/fastedit/tests/language_pack.rs` only if its shared-module stub needs the new pair listed.

## Implementation notes

- Reused gotmpl's module, source pin, licence and `highlights.scm` (copied, as ERB/EJS carry their own copies), and `Icon::Braces`/`WEB`.
- `html.tmpl` resolves ahead of `tmpl`, so it stays in the extension list.
- The grammar has no node for a single action, so `injections.scm` marks `(template)` as the island less `(text)`, as EJS does, rather than naming actions.
- `x.go.html` needed its own compound icon and tint rows, else it drew HTML's.
- `language_pack.rs` needed no change.
