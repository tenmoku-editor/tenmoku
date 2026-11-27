---
task_uid: "01m8cf8a6by2ya14951cjbh1m0"
task: "T445"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh ada passes, including wasm_parity every_extension_highlights_its_sample for ada"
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
    text: "THIRD_PARTY.md has one appended WebAssembly row for ada crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# Ada syntax as a first-party WebAssembly grammar (extensions/grammars/ada)

# Ada syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/ada/`, following
`extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/vhdl/` is the closest: Ada-derived syntax, case-
insensitive keywords). Ada is on the Stack Overflow 2025 survey's list and
common in safety-critical work.

## This language

- Grammar: https://github.com/briot/tree-sitter-ada, directory `src`.
  Pin: master (HEAD b1d2035a83c43c0c66bf249ef8188ddfd12b9ca0, 2026-10-28; also
  the revision nvim-treesitter pins). AdaCore's own author (briot) maintains it.
- Licence: MIT (`LICENSE.txt` upstream: copy it to `LICENSE`). External
  scanner: none. Parser size: 2.4 MB (expect a wasm around 0.7 MB). ABI 14.
  Export `ada`.
- File extensions: adb, ads, ada. (`gpr` project files are a different
  language: leave them.) File names: -. Shebangs: -. Sample:
  `test/sample.adb`.
- Comments: line `--`.
- `parity_needs`: none.
- Queries: the grammar's own `queries/highlights.scm` (MIT, 4.6 KB, no
  predicates); no inlining needed. nvim-treesitter's copy is the same size
  with a comment injection added: stay with the repo's file (no
  `LICENSE-APACHE`) and make `injections.scm` comment-only. Check the
  captures against NAMES/ALIASES.
- Notes: the sample should touch a `with`/`use` clause, a `package` spec and
  body, a `procedure` and a `function` with `in`/`out` parameters, a `record`
  type and an enumeration, `type ... is range`, an array type, a `generic`
  package, a `task` with `entry`/`accept`, `begin ... end`, `if/elsif/else`,
  `case ... when`, `for ... in ... loop`, `while`, `exception ... when`,
  an aspect (`with Pre => ...`), a pragma, a string and character literal,
  based and underscore numbers (`16#FF#`, `1_000`), attributes (`'Length`) and
  `--` comments.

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
- `extension.toml`: `id = "tenmoku.grammar_ada"`, `name = "Ada syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "ada"`, the extensions, file names, `line_comment` /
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
- `test/sample.adb`: 40-120 lines of idiomatic code touching clauses, packages, procedures and functions, types, generics, tasks, control flow, exceptions, aspects, pragmas, literals and comments; the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.adb.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh ada`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `ada` to `THIRD_PARTY.md`'s "Grammars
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
- Change nothing outside `extensions/grammars/ada/` and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.
