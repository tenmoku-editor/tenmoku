---
task_uid: "01m8taxr50hhbdj9f1jwwz0wb4"
task: "T2276"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh jsonnet passes, including wasm_parity every_extension_highlights_its_sample for jsonnet"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed) and cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.jsonnet covers every construct in the spec's sample list and parses with no ERROR or MISSING node; the read golden colours locals, fields (visible, hidden, merge), self/super/dollar, comprehensions, std calls, strings and text blocks, keywords and all three comment forms"
    required: true
    manual: false
  - id: "C4"
    text: "grammar-source.toml pins sourcegraph/tree-sitter-jsonnet ddd075f1939aed8147b7aa67f042eda3fce22790 with LICENSE (MIT) verbatim; highlights.scm uses only fe-syntax capture names and no is?/is-not? predicates; THIRD_PARTY.md has one appended jsonnet row"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench grammar_file_icons passes"
    required: true
    manual: false
---

# Jsonnet syntax as a first-party WebAssembly grammar (extensions/grammars/jsonnet)

# Jsonnet syntax as a first-party WebAssembly grammar (extensions/grammars/jsonnet)

User request (grammar gap study, 2026-12-01: Jsonnet is in nvim-treesitter).
One new directory, `extensions/grammars/jsonnet/`, following
`extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/cue/` and `extensions/grammars/kdl/` are the nearest:
configuration languages).

## This language

- Grammar: https://github.com/sourcegraph/tree-sitter-jsonnet, directory
  `src` (the one nvim-treesitter uses). Pin
  `ddd075f1939aed8147b7aa67f042eda3fce22790` (HEAD, 2024-08-15). Export
  `tree_sitter_jsonnet`, so `grammar = "jsonnet"`,
  `wasm = "tree-sitter-jsonnet.wasm"`. ABI 14.
- Licence: MIT (`LICENSE`, as GitHub reports it; `package.json` has no
  `license`); copy `LICENSE` verbatim.
- External scanner: `src/scanner.c`, plain C (text blocks `|||`), includes
  `wctype.h` and `stdio.h` and uses `iswspace`. Including `stdio.h` is fine
  if nothing calls it; if the module needs an import the wasm stdlib lacks,
  block with the import's name.
- File extensions: `jsonnet`, `libsonnet`. File names: none. Shebangs:
  `jsonnet`. Sample: `test/sample.jsonnet`.
- Comments: `line_comment = "//"`, `block_comment = ["/*", "*/"]` (`#` line
  comments also exist; the editor's toggle uses `//`).
- `parity_needs`: none.
- Queries: adapt upstream's `queries/highlights.scm` at the pin (MIT, same
  repository). It uses old nvim capture names (`@field`, `@parameter`,
  `@repeat`, `@define`, `@text.strong`, `@text.danger`, `@error`) and
  `#is?`/`#is-not?` locals predicates: rename the captures to fe-syntax's
  (`@property`, `@variable.parameter`, `@keyword`, …), drop `@error` and
  `@text.*`, and drop or rewrite the locals-predicate patterns.
  `injections.scm`: comment-only.

## The sample (`test/sample.jsonnet`)

`local` bindings and functions with default parameters, `import` and
`importstr`, objects with `:`, `::` (hidden) and `:::` fields and `+:`,
computed field names `[name]: …`, `self`, `super`, `$`, arrays and array and
object comprehensions (`[x * 2 for x in arr if x > 0]`), `if then else`,
`error "msg"`, `assert … : "msg"`, `std.` library calls (`std.map`,
`std.format`, `std.objectFields`), `%` string formatting, single-, double-
and verbatim (`@'…'`) strings, a `|||` text block, `+` object merge,
`.field` and `["field"]` access, `null`/`true`/`false`, numbers, `//`, `#`
and `/* */` comments.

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
- `extension.toml`: `id = "tenmoku.grammar_jsonnet"`, `name = "Jsonnet syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "jsonnet"`, the extensions, file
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
- `test/sample.jsonnet`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.jsonnet.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh jsonnet`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `jsonnet` to `THIRD_PARTY.md`'s "Grammars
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
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh jsonnet   # then read the golden
scripts/build-grammar-wasm.sh jsonnet
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- Reused: the first-party grammar layout, `scripts/build-grammar-wasm.sh` and
  its `patches` support; no new code or helpers.
- `scanner-reset.patch`: the upstream scanner's globals leak between parses
  (`docs/decisions/jsonnet-scanner-state.md`). Checked natively with the
  vendored tree-sitter: a text block parsed after an unterminated string is an
  `ERROR` without the patch.
- Grammar limit, not patched: a doubled quote in a verbatim string
  (`@'it''s'`) isn't recognised.
