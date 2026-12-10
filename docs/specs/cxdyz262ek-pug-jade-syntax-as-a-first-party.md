---
task_uid: "01m8vb3782ggsbgqcxdyz262ek"
task: "T509"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh pug passes, including wasm_parity every_extension_highlights_its_sample for pug (the module loads; if the scanner's assert needed a patch, it is scanner-assert.patch listed in grammar-source.toml and recorded in docs/decisions/pug-scanner-assert.md)"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed) and cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.pug covers every construct in the spec's sample list and parses with no ERROR or MISSING node; the read golden colours tags, classes and ids, attributes, interpolation, control keywords, mixins and comments, and the code, script. and style. parts as JavaScript and CSS — except \u0026attributes(obj) and a mixin's bare block, which tree-sitter-pug 13e91953 cannot parse: they stay out of the sample and highlights.scm's header lists them as known grammar limits"
    required: true
    manual: false
  - id: "C4"
    text: "grammar-source.toml pins zealot128/tree-sitter-pug 13e9195370172c86a8b88184cc358b23b677cc46 with LICENSE (MIT) verbatim; extension.toml claims pug and jade with line_comment //-; THIRD_PARTY.md has one appended pug row crediting the grammar and every adapted query (LICENSE-APACHE if nvim-treesitter's was used)"
    required: true
    manual: false
---

# Pug (Jade) syntax as a first-party WebAssembly grammar (extensions/grammars/pug) (Mac T2273)

# Pug (Jade) syntax as a first-party WebAssembly grammar (extensions/grammars/pug)

User request (grammar gap study, 2026-12-01: Pug is built into VS Code and in
nvim-treesitter). One new directory, `extensions/grammars/pug/`, following
`extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/handlebars/` and `extensions/grammars/vue/` are the
nearest: an HTML template language with JavaScript injected).

## This language

- Grammar: https://github.com/zealot128/tree-sitter-pug, directory `src`
  (the one nvim-treesitter uses). Pin
  `13e9195370172c86a8b88184cc358b23b677cc46` (HEAD, 2024-11-17). Export
  `tree_sitter_pug`, so `grammar = "pug"`, `wasm = "tree-sitter-pug.wasm"`.
  ABI 14. No other maintained Pug grammar exists.
- Licence: MIT (`LICENSE`, as GitHub reports it). Its `package.json` says
  `"license": "ISC"`: the LICENSE file is what's copied and what
  `extension.toml` states (`MIT`); mention the mismatch in the THIRD_PARTY row.
- External scanner: `src/scanner.c`, plain C (indentation stack), using
  `calloc`/`realloc`/`free` (in the wasm stdlib) and `assert(tmp != NULL)`
  after `realloc` (line 8). The build compiles without `NDEBUG`, so that
  `assert` may import `__assert_fail`, which the wasm stdlib lacks, and the
  module won't load. If it doesn't load for that reason, this card may fix it
  with the README's patch mechanism and nothing else: a
  `scanner-assert.patch` (a `git diff` from the source root, header saying
  why) listed in `grammar-source.toml`'s `patches`, that drops the `assert`
  (keeping the old buffer when `realloc` fails), recorded in
  `docs/decisions/pug-scanner-assert.md` ready to report upstream
  (`luau-scanner-realloc.md` is the model). Any other load error: block.
- File extensions: `pug`, `jade`. File names: none. Shebangs: none. Sample:
  `test/sample.pug`.
- Comments: `line_comment = "//-"` (Pug's unbuffered comment; `//` is
  copied into the HTML). No block comment.
- `parity_needs`: none (JavaScript and CSS are built-ins).
- Queries: adapt upstream's `queries/highlights.scm` at the pin (MIT, same
  repository) and, where it lacks a construct, nvim-treesitter's
  `queries/pug/highlights.scm` and `injections.scm` (Apache-2.0; add
  `LICENSE-APACHE` and give the nvim-treesitter commit you read in the
  header and the THIRD_PARTY row). Upstream maps tag names to `@constant`;
  use `@tag` (and `@tag.builtin` or `@tag` alone for its HTML tag list, per
  fe-syntax's names). Drop `(content) @none`. `injections.scm`: JavaScript
  into the grammar's JavaScript nodes (buffered and unbuffered code, `-`,
  `=`, `!=`, `#{}` interpolation, attribute values that are expressions),
  CSS into `style.` blocks and JavaScript into `script.` blocks, by the node
  names in `src/node-types.json`. Nvim style (`earlier_patterns_win = false`).

## The sample (`test/sample.pug`)

`doctype html`; nested tags by indentation; `.class` and `#id` shorthands;
attributes `(href="/x", class=cls, disabled)` including an expression value
and `&attributes(obj)`; `|` piped text; `tag.` block text; `#{}` and `!{}`
interpolation and `#[em inline]` tags; `-` unbuffered code (a `var` and a JS
`for` loop), `=` and `!=` buffered code; `if`/`else if`/`else`, `unless`,
`case`/`when`/`default`, `each item, i in list` with `else`, `while`;
`mixin card(title)` with `block` and `+card("x")` calls; `include` and
`extends`/`block`/`append`/`prepend`; a `:markdown` filter line; `script.`
and `style.` blocks; `//` and `//-` comments.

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
- `extension.toml`: `id = "tenmoku.grammar_pug"`, `name = "Pug syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "pug"`, the extensions, file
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
- `test/sample.pug`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.pug.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh pug`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `pug` to `THIRD_PARTY.md`'s "Grammars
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
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh pug   # then read the golden
scripts/build-grammar-wasm.sh pug
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- The module loads as pinned: `scripts/build-grammar-wasm.sh pug` passes with
  no patch, so there is no `scanner-assert.patch` and no
  `docs/decisions/pug-scanner-assert.md` (C1's patch clause didn't arise).
- Reused, not written: the directory follows `handlebars/` and `vue/`;
  `LICENSE-APACHE` is the same nvim-treesitter licence `svelte/` ships
  (checked byte-for-byte against nvim-treesitter's `LICENSE` at
  `915f2bd3d4e2a33704bfc476b5137e9befa82f3d`, the commit `vue/` and `svelte/`
  cite; nvim-treesitter's `main` at `d3b72927` has the same pug queries).
- Queries: `highlights.scm` follows nvim-treesitter's pug query, with
  upstream's `(keyword) @keyword` fallback, Angular attribute pattern and
  `{{ }}`/`:` punctuation; tags are `@tag` (the HTML tag list is dropped),
  ids `@constant`, classes `@property` (as `scss/` and `less/` capture a
  class selector; `@type` drew `p.lead`'s tag and class alike in Yohen and
  Hakuji, which trunk's `grammar_colour_distinction` (T2118) refuses).
  `injections.scm` is nvim-treesitter's
  (JavaScript into every `javascript` node: `-`, `=`, `!=`, `#{}`, `{{}}`,
  conditions, iterations, `when` values, expression attribute values, mixin
  arguments, `script.`; Vue attribute values) minus the "comment" language,
  plus CSS into a `style.` block's text and JavaScript into a
  `script(...).` block's, each combined.
- The sample uses `:markdown-it(linkify)` (Pug's documented markdown filter)
  for the spec's `:markdown` filter line.
- Grammar limits found while writing the sample (each listed in
  `highlights.scm`'s header): two of the spec's sample constructs can't be
  written so that the tree has no ERROR or MISSING node, so the sample
  leaves them out. `&attributes(obj)` has no rule: after a tag's
  attributes or a mixin call it's an ERROR (with a space before it, it is
  the tag's text). A mixin's bare `block` is always a `block_definition`
  wanting a name: a MISSING `block_name`, or the next line's tag name taken
  as its name. `!{x}` and `#[em inline]` parse as plain text (no ERROR), so
  they're in the sample but uncoloured. A mixin call is top-level only (an
  ERROR under a tag), so the calls sit at the top level; a variable
  attribute value followed anywhere later by `?` is swallowed by the
  ternary-value token, so the sample has no `?`.
