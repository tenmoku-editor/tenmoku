---
task_uid: "01m8kmsdaa62k3nwxvw0c6jaa9"
task: "T481"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh vbnet passes, including wasm_parity every_extension_highlights_its_sample for vbnet"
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
    text: "THIRD_PARTY.md has one appended WebAssembly row for vbnet crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# Visual Basic (VB.NET) syntax as a first-party WebAssembly grammar (extensions/grammars/vbnet) (Mac T2211)

# Visual Basic (VB.NET) syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/vbnet/`, following
`extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/csharp/` is the .NET sibling; `extensions/grammars/vhdl/` is a case-insensitive keyword-heavy one). VB.NET is on the Stack Overflow survey's list. VBScript and VBA are different languages with their own grammars and cards: leave them (`.vbs`, `.bas`, `.cls`).

## This language

- Grammar: https://github.com/CodeAnt-AI/tree-sitter-vb-dotnet, directory `src`.
  Pin: the newest commit that builds and passes (HEAD cfca210ce8fdcb5245bd9cd5c47ce0a21a8488d5, 2025-07-28; the only grammar for VB.NET found, 25 stars). Export from `parser.c`.
- Licence: `package.json` says MIT but the repo root has NO LICENSE file when vetted (2026-11-28). Re-check at the pin: if there is still no licence text, stop (see below). External scanner: none (no `scanner.c`). Parser size: 10.3 MB parser.c (expect a wasm around 2-3 MB).
- File extensions: vb (leave `vbhtml`, `vbproj`, `vbs`, `bas`, `cls`, `frm` alone). File names: -. Shebangs: -. Sample: `test/sample.vb`.
- Comments: line `'` (REM is also a comment; the manifest takes one form), no block comment.
- `parity_needs`: none.
- Queries: the repo ships no `queries/` directory: write `highlights.scm` against its node names. State in the header that it is first-party work, with no copied query licence. Check captures against NAMES/ALIASES.
- Notes: the sample should touch `Imports`, a `Namespace`, `Module` and `Class` with `Inherits`/`Implements`, `Public`/`Private`/`Shared` members, a `Sub` and a `Function` with `ByVal`/`ByRef` and `As` types, a `Property` with `Get`/`Set`, `Dim ... As New`, `If/ElseIf/Else/End If`, `Select Case`, `For/Next`, `For Each`, `While`, `Do ... Loop`, `Try/Catch/Finally`, a lambda, a string with `""` quoting, `&` concatenation, a date literal, and `'` and `REM` comments. Upstream marks LINQ, XML literals and preprocessor directives as unsupported: keep them out of the sample and list them as known gaps in the close-out.

## Vetting and stop condition

Before writing anything, build the grammar at the pin and parse a real-code sample of 60+ lines of idiomatic VB.NET (a class, a module, `Select Case`, `Try/Catch`, a `For Each`, a property). If the repo still has no LICENSE text, or the grammar produces ERROR/MISSING nodes on that real code, or the module fails to load, STOP: block the card with the licence finding or the exact error and the failing lines. Do not ship a grammar with a licence gap or one that cannot parse ordinary VB.NET.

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
- `extension.toml`: `id = "tenmoku.grammar_vbnet"`, `name = "Visual Basic .NET syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "vbnet"`, the extensions, file names, `line_comment` /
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
- `test/sample.vb`: 40-120 lines of idiomatic code touching imports, namespaces, classes and modules, subs and functions, properties, control flow, try blocks, lambdas, strings and comments; the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.vb.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh vbnet`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `vbnet` to `THIRD_PARTY.md`'s "Grammars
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
- Change nothing outside `extensions/grammars/vbnet/` and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.
