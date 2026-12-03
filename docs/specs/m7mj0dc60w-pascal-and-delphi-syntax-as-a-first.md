---
task_uid: "01m8cf8a1sdpk3sym7mj0dc60w"
task: "T444"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh pascal passes, including wasm_parity every_extension_highlights_its_sample for pascal"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed)"
    required: true
    manual: false
  - id: "C3"
    text: "The sample parses with no ERROR or MISSING node in the host tree, and its golden was generated and read: every token class in the card is coloured"
    required: true
    manual: false
  - id: "C4"
    text: "THIRD_PARTY.md has one appended WebAssembly row for pascal crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# Pascal and Delphi syntax as a first-party WebAssembly grammar (extensions/grammars/pascal)

# Pascal and Delphi syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/pascal/`,
following `extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/vhdl/` is the closest: a keyword-heavy,
case-insensitive language). Delphi is on the Stack Overflow 2025 survey's
list; this grammar covers Delphi and Free Pascal.

## This language

- Grammar: https://github.com/Isopod/tree-sitter-pascal, directory `src`.
  Pin: master (HEAD 3a274dce7346b7d5e3238ff7450e0a45c0701d78, 2026-11-22;
  nvim-treesitter pins the older 042119eca2e18a60e56317fb06ee3ba5c32cb447,
  but the repo's own query is the one to use).
- Licence: MIT (`LICENSE`, verified through the licence API). External
  scanner: none. Parser size: 3.7 MB (expect a wasm around 1 MB). ABI 14.
  Export `pascal`.
- File extensions: pas, pp, dpr, dpk, lpr (leave `inc` and `dfm`/`lfm`
  alone). File names: -. Shebangs: -. Sample: `test/sample.pas`.
- Comments: line `//`, block `{` `}` (Pascal also has `(*` `*)`; the manifest
  takes one pair, so use the braces).
- `parity_needs`: none (see the asm injection below).
- Queries: the grammar's own `queries/highlights.scm` (MIT, 6.7 KB,
  14 `#match?` predicates, all supported); no inlining needed. Check its
  captures against NAMES/ALIASES (`@spell` and legacy names like
  `@include`, `@repeat` are handled or dropped as the README says).
  nvim-treesitter's `highlights.scm` (Apache-2.0, 8.5 KB) is a richer
  alternative but uses six `#lua-match?`; stay with the repo's file unless
  the golden looks thin. Injections: nvim's `asmBody` -> `asm` pattern is
  only possible if the `asm` directory (the Assembly card) has landed:
  then add `parity_needs = ["asm"]` and the pattern, else leave
  `injections.scm` comment-only.
- Notes: the sample should touch `program` or `unit` with
  `interface`/`implementation`, `uses`, `type` with a `class` (visibility
  sections, `constructor`/`destructor`, `property`), a `record`, an
  `enum`, `procedure`/`function` with `var`/`const` parameters, `begin ...
  end`, `if/then/else`, `for ... to/downto`, `while`, `repeat ... until`,
  `case`, `try ... except/finally`, a string with `''` quoting, a `#13`
  character code, a hex `$FF` number, a set `[a..b]`, and all three comment
  forms. Delphi form files (`.dfm`) are a separate grammar and out of scope.

## Requirements

- `grammar-source.toml` in the git form (`git`, `rev` = a full 40-hex commit,
  `src`, `grammar`) unless the notes say otherwise. Pin the newest commit that
  builds and passes; take `grammar` from the `tree_sitter_<x>` export in
  `parser.c`, which also fixes `wasm = "tree-sitter-<x>.wasm"`. Add
  `parity_needs` exactly as "This language" says.
- `LICENSE` (and any `LICENSE-*`/`NOTICE`) copied verbatim from the grammar at
  that commit; a `LICENSE.md` upstream is copied to `LICENSE` (the well-formed
  check admits only `LICENSE`, `LICENSE-*` and `NOTICE`). Queries from
  nvim-treesitter are Apache-2.0: add `LICENSE-APACHE` and say so as `kotlin/`
  does. Don't copy Helix or Zed queries (MPL-2.0 / mixed).
- `extension.toml`: `id = "tenmoku.grammar_pascal"`, `name = "Pascal syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "pascal"`, the extensions, file names, `line_comment` /
  `block_comment` and `shebangs` above, and `earlier_patterns_win` matching
  the query's convention (tree-sitter style: true; nvim style: false). No
  `packs` or other new keys.
- `highlights.scm`: self-contained (inline anything a `; inherits:` line
  pulls in, adapted to this grammar's node names); captures in fe-syntax's
  vocabulary (`crates/fe-syntax/src/highlight.rs` NAMES/ALIASES). Drop
  patterns using predicates or directives fe-syntax doesn't support
  (`#offset!`, `#gsub!`, `#has-ancestor?`, `#set! priority`, `#lua-match?`
  unless rewritten as `#match?`) rather than leaving them inert. Each query
  file's header says where it came from, at which commit, under what
  licence, and what changed (`extensions/grammars/astro/` is the model).
- `injections.scm`: only injections into languages that exist (built-ins,
  or first-party directories listed in `parity_needs`); a comment-only file
  if none. No locals, folds, indents or outline queries.
- `test/sample.pas`: 40-120 lines of idiomatic code touching units and programs, classes and records, procedures and functions, control flow, try blocks, strings, hex numbers and all comment forms; the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.pas.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh pascal`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `pascal` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table, giving the source as `grammar-source.toml`
  does and the licence, and naming in that licence cell every adapted query
  source with its commit and licence (as the astro, svelte and hlsl rows do).
  That row is where adapted queries are credited: add nothing to "Code copied
  or adapted into this repository" (that table and its checks,
  `crates/fastedit/tests/third_party.rs` and `tests/notice.rs`, cover
  `crates/` and `kiln/` only and want NOTICE entries; settled on T1463
  Astro), and don't touch NOTICE. Append only; don't reorder or edit other
  rows. `THIRD_PARTY.md` is in `regatta.toml`'s `shared_append_only`, which
  is why it isn't in this card's scope.
- Change nothing outside `extensions/grammars/pascal/` and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.
