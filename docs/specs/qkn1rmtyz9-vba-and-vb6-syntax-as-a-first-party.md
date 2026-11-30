---
task_uid: "01m8kmsdm9smk8pcqkn1rmtyz9"
task: "T483"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh vba passes, including wasm_parity every_extension_highlights_its_sample for vba"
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
    text: "THIRD_PARTY.md has one appended WebAssembly row for vba crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# VBA and VB6 syntax as a first-party WebAssembly grammar (extensions/grammars/vba) (Mac T2213)

# VBA and VB6 syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/vba/`, following
`extensions/grammars/README.md` and the existing grammars. Scope is VBA (Excel/Access/Word exported modules) and VB6, which share one core. VBScript (`.vbs`) and VB.NET (`.vb`) have their own cards: leave them. Check first that `cls` (LaTeX) and the other extensions below do not collide with a built-in or another grammar; `cls` is claimed by `extensions/grammars/latex/`, so leave it out.

## This language

- Grammar: https://github.com/harumiWeb/tree-sitter-vba. The repo holds two parsers from one core: `vba/` and `vb6/`. Use `vba/` (`src` directory under it; confirm the layout at the pin: if `src/parser.c` is generated only on release, take the npm/release tarball or the committed `src`, and say so in `grammar-source.toml`). Pin: the newest commit that builds and passes (HEAD 83c5c3c3c7210468fb6745b585b5fb6532aa2376, 2026-09-27).
- Licence: MIT (`LICENSE`); the repo also carries `THIRD_PARTY_LICENSE.md`: copy it verbatim as a `LICENSE-*` file only if it covers files that are in `src` or the query you use, and say what it covers. Alternatives vetted: arrmee-wt/tree-sitter-vba (licence "other", skipped), gabriel-gubert/tree-sitter-vba (MIT, last push 2025-05).
- File extensions: bas, frm (not `cls`: LaTeX owns it; `ctl`/`vb6` forms are out of scope). File names: -. Shebangs: -. Sample: `test/sample.bas`.
- Comments: line `'`, no block comment.
- `parity_needs`: none.
- Queries: the repo's own `queries/highlights.scm` (MIT); check captures and predicates against NAMES/ALIASES.
- Notes: the sample should touch `Option Explicit`, `Attribute VB_Name`, `Public`/`Private` `Sub` and `Function` with `ByVal`/`ByRef`/`Optional` and `As` types, `Dim x As Long`, `Const`, a `Type ... End Type`, an `Enum`, `If/ElseIf/Else`, `Select Case`, `For/Next`, `For Each`, `Do ... Loop`, `With`, `Set ws = ThisWorkbook.Worksheets("A")`, `On Error GoTo handler` and a label, `#If`/`#End If`, a `Declare` statement, a string with `""` quoting, and `'` and `Rem` comments.

## Vetting and stop condition

Before writing anything, build the grammar at the pin and parse a real-code sample of 60+ lines of VBA (an Excel macro module with a `Type`, `Select Case`, `On Error GoTo`, `With` and `For Each`). If it produces ERROR/MISSING nodes on that real code, or the module fails to load, or the build needs more than the committed sources, STOP: block the card with the exact error. Do not ship a grammar that cannot parse ordinary VBA.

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
- `extension.toml`: `id = "tenmoku.grammar_vba"`, `name = "VBA syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "vba"`, the extensions, file names, `line_comment` /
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
- `test/sample.bas`: 40-120 lines of idiomatic code touching module attributes, declarations, procedures, types and enums, control flow, error handling, object use, strings and comments; the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.bas.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh vba`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `vba` to `THIRD_PARTY.md`'s "Grammars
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
- Change nothing outside `extensions/grammars/vba/` and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.

## Implementation notes

- Source change: tree-sitter-vba (harumiWeb) doesn't commit `vba/src/parser.c` at the pinned commit 83c5c3c or tag v0.14.5 (it is gitignored, generated only for the npm release), and it isn't on crates.io. Per the Mac ruling (scope rev 3), `grammar-source.toml` gained an npm-tarball form (`registry = "npm"`, `package`, `version`, `sha256`, `src`, `grammar`): `scripts/build-grammar-wasm.sh` fetches and verifies the tarball; `wasm_parity.rs` accepts the form; `README.md` documents it; `publish-grammar-registry.sh` names it in release notes; `scripts/test-build-grammar-wasm.sh` tests the fetch offline. fe-registry and package-language-pack.sh don't read `grammar-source.toml`, so need no change. gabriel-gubert/tree-sitter-vba (db2de17) was rejected: no Select Case, With, For Each, Type, Enum, Set, Option, Attribute, labels or `""` strings.
- The grammar names no keyword tokens, so upstream's query captures whole statements as `@keyword`. `highlights.scm` keeps that and adds, after it, captures that claim identifiers, brackets, delimiters and operators again, and the declaration statements upstream omits (Sub, Function, Dim, Const, End Sub...).
- `THIRD_PARTY_LICENSE.md` upstream covers example fixtures, not the package or the query: not copied.
