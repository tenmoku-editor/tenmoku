---
task_uid: "01m8vb37enpajeas3rfexy8nqa"
task: "T510"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh helm passes, including wasm_parity every_extension_highlights_its_sample for helm"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed) and cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.tpl covers the spec's sample list and parses with no ERROR or MISSING node; the read golden colours the YAML keys, values and comments through the combined yaml injection, and the actions, Helm/Sprig functions and .Values/.Release/.Chart heads as Go template"
    required: true
    manual: false
  - id: "C4"
    text: "grammar-source.toml pins ngalaiko/tree-sitter-go-template 06b2fd2ac32a7be71cdcf925eeeb868a68e2acde, src dialects/helm/src, grammar helm; extension.toml claims file_names [_helpers.tpl] and no extensions; nothing under crates/ changes; THIRD_PARTY.md has one appended helm row"
    required: true
    manual: false
---

# Helm chart templates syntax as a first-party WebAssembly grammar on go-template's helm dialect, with YAML injected (extensions/grammars/helm) (Mac T2274)

# Helm chart templates syntax as a first-party WebAssembly grammar (extensions/grammars/helm)

User request (grammar gap study, 2026-12-01: Helm templates are in the
JetBrains Kubernetes plugin and in nvim-treesitter as `helm`). Helm templates
are Go templates inside YAML. We already ship Go templates
(`extensions/grammars/gotmpl/`, ngalaiko/tree-sitter-go-template at
`06b2fd2ac32a7be71cdcf925eeeb868a68e2acde`), whose text between actions is
left plain. That repository also ships a `helm` dialect at the same commit:
the same parser exported as `tree_sitter_helm`, so a separate language can
carry different queries. This card adds `extensions/grammars/helm/` on that
dialect, injecting YAML (a built-in) into the text.

## This language

- Grammar: https://github.com/ngalaiko/tree-sitter-go-template at
  `06b2fd2ac32a7be71cdcf925eeeb868a68e2acde` (gotmpl's pin; HEAD on
  2026-12-01), directory `dialects/helm/src` (its `parser.c` exports
  `tree_sitter_helm`, ABI 15, no scanner). `grammar = "helm"`,
  `wasm = "tree-sitter-helm.wasm"`. A different export from gotmpl's, so the
  two directories don't share a module; keep the same `git`/`rev` as gotmpl
  anyway, and if `wasm_parity` objects to two directories pinning the same
  commit with different `src`, block with its message.
- Licence: MIT (`LICENSE` at the root); copy it verbatim (identical to
  gotmpl's).
- File claims: `file_names = ["_helpers.tpl"]` (every chart's helper file;
  it makes the install offer appear in a chart) and no extensions: `.tpl` is
  Smarty's and others' too, and `templates/*.yaml` can't be claimed by a
  manifest. Chart files are chosen by path instead: the mappings card in this
  batch adds `templates/*.yaml`, `templates/*.yml` and `templates/*.tpl` ->
  `helm` to fe-syntax's path rules, used when helm is installed (a YAML file
  stays `yaml` otherwise). This card doesn't depend on it; the two together
  make chart templates open as Helm. Don't touch `crates/fe-syntax` here.
- Comments: `block_comment = ["{{/*", "*/}}"]`, as gotmpl.
- `parity_needs`: none (YAML is a built-in).
- Queries: `highlights.scm` starts from gotmpl's (ours, written for this
  repository from upstream's `queries/highlights.scm`, MIT) and adds Helm's
  and Sprig's functions as `@function.builtin` (`include`, `tpl`,
  `required`, `toYaml`, `fromYaml`, `toJson`, `nindent`, `indent`, `quote`,
  `squote`, `default`, `empty`, `coalesce`, `lookup`, `b64enc`, `sha256sum`,
  `printf`, `trim`, `upper`, `lower`, `replace`, `semverCompare`, `list`,
  `dict`, `merge`, `hasKey`, `get`, `set`, `ternary`, `fail`), and `.Values`,
  `.Release`, `.Chart`, `.Capabilities`, `.Template`, `.Files` heads as
  `@variable.builtin`. Its header says what it took from gotmpl's.
  `injections.scm`: `((text) @injection.content (#set! injection.language "yaml") (#set! injection.combined))`
  (nvim-treesitter's helm injection, Apache-2.0: one pattern, credit it in
  the header; check fe-syntax's combined injections in
  `crates/fe-syntax/src/injection.rs` accept it as written).

## The sample (`test/sample.tpl`)

A sample's name only has to start with `sample.` (gomod's is `sample.mod`).
Contents: a Deployment template, not just
helpers, so the YAML injection is exercised: `{{- define "app.name" -}}` /
`{{- end }}` helpers, `{{ include "app.name" . | nindent 4 }}`,
`{{ .Values.image.repository }}:{{ .Values.image.tag | default .Chart.AppVersion }}`,
`{{- if .Values.ingress.enabled }}` / `else` / `end`, `{{- range $k, $v := .Values.env }}`,
`{{- with .Values.resources }}`, `{{ toYaml . | nindent 12 }}`,
`{{ required "msg" .Values.x }}`, `{{/* comment */}}`, whitespace-trimming
`{{-`/`-}}`, and around them ordinary YAML: mappings, a sequence, a quoted
string, a number, a `#` comment, a block scalar. The golden must colour the
YAML keys and values as YAML and the actions as Go template.

## Requirements (as every first-party grammar card)

- `grammar-source.toml` in the git form (`git`, `rev` = the full 40-hex
  commit above, `src`, `grammar`), with a comment line per key as the
  existing directories have. Take `grammar` from the `tree_sitter_<x>` export
  in `parser.c`, which also fixes `wasm = "tree-sitter-<x>.wasm"` (`-` for
  `_`). Confirm `LANGUAGE_VERSION` in `parser.c` before pinning.
- `LICENSE` (and any `LICENSE-*`/`NOTICE`) copied verbatim from the grammar at
  that commit; a `LICENSE.md` upstream is copied to `LICENSE` (the well-formed
  check admits only `LICENSE`, `LICENSE-*` and `NOTICE`). Queries taken from
  nvim-treesitter are Apache-2.0: add `LICENSE-APACHE` and say so, as
  `extensions/grammars/kotlin/` does. Don't copy Helix or Zed queries
  (MPL-2.0 or mixed).
- `extension.toml`: `id = "tenmoku.grammar_helm"`, `name = "Helm template syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "helm"`, the extensions, file
  names, shebangs and comment tokens above, and `earlier_patterns_win`
  matching the query's convention (tree-sitter style: true; nvim style:
  false). No `packs` and no other new keys.
- `highlights.scm`: self-contained (inline anything a `; inherits:` line pulls
  in, adapted to this grammar's node names); every capture one of fe-syntax's
  highlight names or a more specific one (`crates/fe-syntax/src/highlight.rs`
  `NAMES`/`ALIASES`); a predicate-only capture starts with `_`. Drop patterns
  using predicates or directives fe-syntax doesn't support (`#offset!`,
  `#gsub!`, `#has-ancestor?`, `#set! priority`, `#lua-match?` unless rewritten
  as `#match?`, `#is?`/`#is-not?`) rather than leaving them inert. The header
  says where the file came from, at which commit, under what licence, and
  what changed (`extensions/grammars/astro/` is the model).
- `injections.scm`: only injections into languages that exist (built-ins, or
  first-party directories listed in `parity_needs`); a comment-only file if
  none. No locals, folds, indents or outline queries.
- `test/sample.tpl`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.tpl.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh helm`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `helm` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table, giving the source as `grammar-source.toml`
  does and the licence, and naming in that licence cell every adapted query
  source with its commit and licence (as the astro, svelte and hlsl rows do).
  Add nothing to "Code copied or adapted into this repository" (settled on
  T1463), and don't touch NOTICE. Append only. `THIRD_PARTY.md` is in
  `regatta.toml`'s `shared_append_only`, which is why it isn't in scope.
- File icon: the icon rows for this language's extensions and file names
  land ahead of it in the batch's icon card (this card depends on it), as
  T2263 mapped Pascal and pip requirements ahead. Don't edit
  `kiln/crates/kiln-ui/src/file_icons_tinted.rs` here; if T2263's guard
  `tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon`
  (fe-workbench) fails for this language, block with its message.
- Change nothing outside this card's scope and that appended row. If the
  module won't load (ABI, the table validator in
  `vendor/tree-sitter/src/wasm_store.c`, a libc import the wasm stdlib lacks —
  `vendor/tree-sitter/src/wasm-stdlib/imports.txt` lists what it has — over
  `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline), or a built-in or another
  directory already claims an extension, block the card with the exact error:
  fixing fe-syntax, the vendored tree-sitter or the build script is out of
  scope. (Memory: c-sharp once tripped the validator's supertype check; the
  build passing is the test.) Writing a grammar from scratch is not this
  card's job either.

## Checks

```sh
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh helm   # then read the golden
scripts/build-grammar-wasm.sh helm
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- Reused gotmpl's `extensions/grammars/gotmpl/highlights.scm` verbatim as the
  base of `helm/highlights.scm` (the helm dialect is the same parser), and its
  `LICENSE` (byte-identical to upstream's). `LICENSE-APACHE` is
  nvim-treesitter's `LICENSE` at `692b051b09935653befdb8f7ba8afdb640adf17b`,
  the same text as `extensions/grammars/latex/LICENSE-APACHE`.
- `parser.c` in `dialects/helm/src` is ABI 15 and exports `tree_sitter_helm`;
  `wasm_parity` accepted two directories pinning the same commit with
  different `src`.
- `injections.scm` is the one YAML pattern of nvim-treesitter's helm
  injections, unchanged; fe-syntax combines siblings under one parent, so each
  `if`/`range`/`with`/`define` body is its own YAML layer. The golden still
  colours every key, value and comment, block scalar included.
- The Helm builtins are matched only as `function_call` functions, so a
  field named `list` or `get` stays a property. `$.Values`-style heads are
  matched too. The spec's function list is covered (printf by gotmpl's own
  builtin pattern), plus `fromJson`, `b64dec`, `trimPrefix`, `trimSuffix`,
  `trunc` and `toString`.
- `extension.toml` has `license = "MIT"`, the grammar's SPDX id as the spec
  asks (gdscript's precedent for Apache-2.0 nvim queries); no `packs`.
