---
task_uid: "01m8kmsdf9bwc5tzsh939g5ag6"
task: "T482"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh vbscript passes, including wasm_parity every_extension_highlights_its_sample for vbscript"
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
    text: "THIRD_PARTY.md has one appended WebAssembly row for vbscript crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# VBScript syntax as a first-party WebAssembly grammar (extensions/grammars/vbscript) (Mac T2212)

# VBScript syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/vbscript/`, following
`extensions/grammars/README.md` and the existing grammars (`extensions/grammars/vhdl/` is the closest in keyword style). Scope is VBScript: Windows Script Host `.vbs`/`.vbe` scripts. VBA/VB6 is a different dialect (typed `Dim x As Long`, `Option Explicit` modules, `.bas`/`.cls`/`.frm`) with its own upstream grammar and its own card: leave it. Classic ASP (`.asp`, HTML with `<% %>`) is out of scope.

## This language

- Grammar: https://github.com/SasaCetkovic/tree-sitter-vbscript, directory `src`.
  Pin: the newest commit that builds and passes (HEAD 9581e3bc69d5f27ae0fb36384fbc25b109ab674b, 2026-11-22). Export from `parser.c`.
- Licence: MIT (`LICENSE`). External scanner: none. Parser size: 0.77 MB parser.c (expect a wasm well under 1 MB). Alternatives vetted and rejected: JJK96/tree-sitter-vbscript (no licence), WhiteKr/tree-sitter-vbscript (no licence file; Classic ASP focus), lambdamechanic/tree-sitter-vbscript (no licence).
- File extensions: vbs, vbe. File names: -. Shebangs: -. Sample: `test/sample.vbs`.
- Comments: line `'` (REM is also a comment), no block comment.
- `parity_needs`: none.
- Queries: the grammar's own `queries/highlights.scm` (MIT, 2.8 KB); check its captures and predicates against NAMES/ALIASES and drop what fe-syntax does not support. Ignore its `tags.scm`/`folds.scm`.
- Notes: the sample should touch `Option Explicit`, `Dim`/`ReDim Preserve`/`Const`, `Sub` and `Function` with `ByVal`/`ByRef`, a `Class` with `Property Get/Let/Set` and `Public`/`Private`, `If/ElseIf/Else`, single-line `If`, `Select Case`, `For/Next`, `For Each`, `Do While/Until ... Loop`, `While/Wend`, `On Error Resume Next`, `Set x = CreateObject(...)`, `With`, a string with `""` quoting, `&` concatenation, hex `&HFF`, a `#1/1/2000#` date, `Nothing`/`Empty`/`Null`, and `'` and `REM` comments. Keep `.bas` out of this card's extensions.

## Vetting and stop condition

Before writing anything, build the grammar at the pin and parse a real-code sample of 60+ lines of VBScript (a WSH script using `CreateObject`, a `Class` with properties, `Select Case`, `On Error Resume Next`). If it produces ERROR/MISSING nodes on that real code, or the module fails to load, STOP: block the card with the exact error and the failing lines. Do not ship a grammar that cannot parse ordinary VBScript.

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
- `extension.toml`: `id = "tenmoku.grammar_vbscript"`, `name = "VBScript syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "vbscript"`, the extensions, file names, `line_comment` /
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
- `test/sample.vbs`: 40-120 lines of idiomatic code touching declarations, procedures, classes, control flow, error handling, object creation, strings, literals and both comment forms; the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.vbs.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh vbscript`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `vbscript` to `THIRD_PARTY.md`'s "Grammars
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
- Change nothing outside `extensions/grammars/vbscript/` and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.
