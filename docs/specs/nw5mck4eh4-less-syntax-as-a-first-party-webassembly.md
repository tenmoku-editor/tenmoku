---
task_uid: "01m8tbzq6r1hxnwcnw5mck4eh4"
task: "T442"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh less passes, including wasm_parity every_extension_highlights_its_sample for less"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed) and cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.less covers the spec's sample list except two constructs the pinned grammar has no rule for (the ~\"escaped\" string and a detached ruleset with its call), substituting e(\"...\"), single-comparison guards and '@media screen and (min-width: @tablet)' for the rest, and parses with no ERROR or MISSING node; its golden was generated and read: variables, mixins, guards, interpolation, // and /* */ comments, properties, selectors and values are each coloured; the two gaps are listed in the spec's Implementation notes as a grammar follow-up"
    required: true
    manual: false
  - id: "C4"
    text: "grammar-source.toml pins jimliang/tree-sitter-less e5ae6245f841b5778c79ac93b28fa4f56b679c5d with LICENSE (from LICENSE.md) verbatim and LICENSE-CSS for the inlined tree-sitter-css 0.25.0 query; extension.toml claims less with line_comment // and block_comment /* */"
    required: true
    manual: false
  - id: "C5"
    text: "THIRD_PARTY.md has one appended less row crediting the grammar, tree-sitter-css 0.25.0's query and mdovale/tree-sitter-less's query with commits and licences; Vue/Svelte lang=less injections are untouched and named as a follow-up in the close-out"
    required: true
    manual: false
---

# Less syntax as a first-party WebAssembly grammar (extensions/grammars/less) (Mac T2272)

# Less syntax as a first-party WebAssembly grammar (extensions/grammars/less)

User request (grammar gap study, 2026-12-01: Less is built into VS Code and
bundled in JetBrains; nvim-treesitter has no parser). One new directory,
`extensions/grammars/less/`, following `extensions/grammars/README.md` and the
existing grammars. `extensions/grammars/scss/` is the model: a CSS superset
whose grammar extends tree-sitter-css and whose `highlights.scm` inlines
tree-sitter-css's query.

`.less` files open as plain text today. The CSS server already lists `less`
(`crates/fe-lsp/src/registry.rs`, "less has no grammar yet; listing it gives
one the server"), so once this grammar is installed `.less` files also get
vscode-css-language-server; nothing to change there. The `.less` file icon
already exists (`file_icons_tinted.rs`: `less` -> `BrandCss3`, web tint), so
this card has no icon dependency.

## This language

- Grammar: https://github.com/jimliang/tree-sitter-less, directory `src`.
  Pin `e5ae6245f841b5778c79ac93b28fa4f56b679c5d` (HEAD, 2025-10-29; crates.io
  `tree-sitter-less` 1.0.0 is the same project). Export `tree_sitter_less`, so
  `grammar = "less"`, `wasm = "tree-sitter-less.wasm"`. ABI 14.
- Why this one: the only Less grammar with a generated `parser.c` and a
  licence. It is `grammar(CSS, …)` over tree-sitter-css (^0.20) adding
  variables, mixins with guards (`when`), `:extend`, `each`, `@plugin`,
  `@import (options)`, `@{var}` interpolation, `$prop`/`@@var` and `//`
  comments (`js_comment`). Vetted 2026-12-01: mdovale/tree-sitter-less
  (`02988c765d30adb0476657b5d220e8dfde1c07d3`, MIT) is a copy with the same
  `grammar.js`/`parser.c` and a fuller MIT `queries/highlights.scm`;
  iceprosurface/tree-sitter-less has only a LICENSE; codepen/tree-sitter-less
  has no licence. No nvim-treesitter parser exists.
- Licence: MIT (`LICENSE.md` at the root, Amaan Qureshi and Jim Liang);
  copy it to `LICENSE`. External scanner: `src/scanner.c`, plain C, includes
  `wctype.h`, uses `iswalnum`/`iswspace` only (in the wasm stdlib).
- File extensions: `less`. File names: none. Shebangs: none. Sample:
  `test/sample.less`. Nothing else claims `less`.
- Comments: `line_comment = "//"`, `block_comment = ["/*", "*/"]`.
- `parity_needs`: none.
- Queries: upstream's own `queries/highlights.scm` at the pin is tiny (364
  bytes). Build `highlights.scm` as scss's is built: tree-sitter-css's
  `queries/highlights.scm` inlined first (the crate fe-syntax links,
  `tree-sitter-css` 0.25.0, MIT: add its text as `LICENSE-CSS`, as scss does),
  then Less patterns adapted from upstream's file and from
  mdovale/tree-sitter-less's `queries/highlights.scm` at the commit above
  (MIT, same copyright holders as the grammar; credit it in the header and the
  THIRD_PARTY row). Check every node name against this grammar's
  `src/node-types.json`: it extends tree-sitter-css ^0.20, so a 0.25 pattern
  naming a node this grammar lacks must be dropped or the query won't
  compile. Captures: `(variable)` `@variable`, mixin definitions and calls
  `@function`, `when` and guard operators `@keyword`/`@operator`,
  `(js_comment)` and `(comment)` `@comment`, `@import`/`@plugin`/`@media`
  `@keyword`, `!important` `@keyword`, interpolation braces
  `@punctuation.special`. Nvim style (`earlier_patterns_win = false`).
  `injections.scm`: comment-only.
- Not in scope: Vue's and Svelte's `<style lang="less">` inject `scss` today
  (`extensions/grammars/vue/injections.scm`,
  `extensions/grammars/svelte/injections.scm`). Pointing them at `less` is a
  follow-up after T2205, which owns those two files now. Say so in the
  close-out.

## The sample (`test/sample.less`)

`@import (reference) "x.less";`, `@plugin "p";`, variables and
`@{var}`-interpolated selectors and properties, `@@name`, `$prop`, nested
rules with `&` and `&-suffix`, a mixin definition with parameters and
defaults, a guarded mixin (`.m(@a) when (iscolor(@a)) { … }`), mixin calls
with and without `!important`, `:extend(.a all)`, operations (`@w * 2`,
`(@a + 5) / 2`), colour functions (`darken(@c, 10%)`), `~"escaped"`, a
detached ruleset and its call, maps (`@config[key]`), `each(@list, { … })`,
`@media` with a variable, `//` and `/* */` comments, `!important`.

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
- `extension.toml`: `id = "tenmoku.grammar_less"`, `name = "Less syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "less"`, the extensions, file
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
- `test/sample.less`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.less.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh less`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `less` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table, giving the source as `grammar-source.toml`
  does and the licence, and naming in that licence cell every adapted query
  source with its commit and licence (as the astro, svelte and hlsl rows do).
  Add nothing to "Code copied or adapted into this repository" (settled on
  T1463), and don't touch NOTICE. Append only. `THIRD_PARTY.md` is in
  `regatta.toml`'s `shared_append_only`, which is why it isn't in scope.
- File icon: `less` already has a row (`BrandCss3`, web tint) in
  `kiln/crates/kiln-ui/src/file_icons_tinted.rs`, so this card needs no icon
  change and doesn't depend on the batch's icon card; T2263's guard
  `tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon`
  (fe-workbench) must still pass once T2263 has landed.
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
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh less   # then read the golden
scripts/build-grammar-wasm.sh less
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- Reused `extensions/grammars/scss/` as the model: the same `LICENSE-CSS`
  (tree-sitter-css 0.25.0's licence, byte-identical to the crate's), the same
  nvim-order adaptation of the inlined CSS query (`(plain_value) @string`
  ahead of its `^--` pattern, the `^--` property pattern after
  `(property_name) @property`), and the comment-only `injections.scm`.
- Every tree-sitter-css 0.25.0 pattern names a node or token this grammar has
  (checked against `src/node-types.json`), so the CSS query is inlined whole.
- `parser.c` is `LANGUAGE_VERSION 14` and exports `tree_sitter_less`; the
  mdovale copy's `parser.c` is byte-identical to the pin's.
- Grammar gaps found writing the sample (checked by parsing each construct
  alone with a native build of the pinned parser): this grammar has no rule
  for `~"escaped"` strings, detached rulesets (`@d: { … }` is an ERROR, and
  `@d();` parses as a postcss statement with a MISSING integer), so map
  definitions (`@config: { key: v }`) fail too; a guard must be one binary
  comparison (`when (iscolor(@a))`, `when (default())`, `and`/`not` guards
  and Less's `=` are ERRORs); `@media @var` is an ERROR; mixin definitions
  nested in a block (`#ns { .m() { } }`) are ERRORs; `;`-separated mixin
  arguments are ERRORs. The sample therefore uses the parseable forms:
  `e("…")` for an escaped value, `when (lightness(@a) >= 50%)` and
  `when (@a > 10)` for guards, `@media screen and (min-width: @tablet)` for
  a media query with a variable, and `@config[key]` as a lookup only (the
  map coming from the referenced import). There is no parseable detached
  ruleset or call, so the sample has none.
- Grammar follow-up (C3, rev 2): `~"escaped"` strings and detached rulesets
  with their call (`@d: { … }`, `@d();`, and so map definitions) have no rule
  in the pinned grammar and are left out of the sample. Supporting them means
  a grammar change upstream (or a fork with a regenerated `parser.c`), then
  adding both to `test/sample.less`.
- Follow-up: Vue's and Svelte's `<style lang="less">` still inject `scss`
  (`extensions/grammars/vue/injections.scm`,
  `extensions/grammars/svelte/injections.scm`); pointing them at `less` is a
  follow-up after T2205, which owns those files.
