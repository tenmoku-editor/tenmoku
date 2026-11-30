---
task_uid: "01m8kmsds7kn24d0tvd1w15g7n"
task: "T484"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh cobol passes, including wasm_parity every_extension_highlights_its_sample for cobol"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed)"
    required: true
    manual: false
  - id: "C3"
    text: "The fixed-format sample (sequence numbers, column-7 comment and continuation lines, areas A and B, text past column 72) parses with no ERROR or MISSING node, comment and continuation lines are not coloured as code, and its golden was generated and read"
    required: true
    manual: false
  - id: "C4"
    text: "A .cpy copybook resolves to cobol, not python, and the free-format result is stated in the close-out (supported, or a stated gap)"
    required: true
    manual: false
  - id: "C5"
    text: "THIRD_PARTY.md has one appended WebAssembly row for cobol crediting the grammar and every adapted query source with commit and licence"
    required: true
    manual: false
---

# COBOL syntax as a first-party WebAssembly grammar (extensions/grammars/cobol) (Mac T2214)

# COBOL syntax as a first-party WebAssembly grammar

Filler card: one new directory, `extensions/grammars/cobol/`, following
`extensions/grammars/README.md` and the existing grammars (`extensions/grammars/fortran/` is the nearest: a fixed-column heritage language). Copybooks are COBOL. The card exists to colour real mainframe-style source, so column handling is the point, not a footnote.

## This language

- Grammar: https://github.com/yutaro-sakamoto/tree-sitter-cobol, directory `src`.
  Pin: the newest commit that builds and passes (HEAD 550020ddf42ef9b718ad897868a9308d2afcda35, 2026-09-09; repo pushed 2026-10-29). Export from `parser.c`. Alternatives vetted: BloopAI (2024), willswire (2025), Tomatio13 and analect-dev (forks, 2026), Spantree enterprise (licence "other").
- Licence: MIT (`LICENSE`). External scanner: `scanner.c` (plain C, 6 KB; it handles columns: prefix columns 1-6, the column-7 indicator for comment lines, and text past column 72). Parser size: 30.7 MB parser.c, the largest in the tree by far: expect a multi-MB wasm. Check it against `MAX_GRAMMAR_BYTES` = 16 MiB and the load deadline early.
- File extensions: cob, cbl, cobol, cpy (copybook), ccp. File names: -. Shebangs: -. Sample: `test/sample.cbl`. `crates/fe-syntax/src/language.rs` has a markdown-fence alias row `("cpy", "python")` (around line 394): find out whether that table shadows file-extension lookup. If it does, delete that one row and add `crates/fe-syntax/src/language.rs` to scope (one line, nothing else); if it only maps fence names, leave it and say so in the close-out.
- Comments: the manifest takes `line_comment = "*>"` (the grammar's inline comment); fixed-format `*` in column 7 and `/` are handled by the scanner, not the manifest.
- `parity_needs`: none.
- Queries: the repo has only `queries/sample.scm` (183 bytes, not a highlight query): write `highlights.scm` against the grammar's node names (division/section/paragraph names, `PIC` clauses, level numbers, literals, comments, `copy_statement`, verbs, `comment_entry`), first-party work with no copied query licence, header saying so. Check captures against NAMES/ALIASES.
- Notes: the sample is fixed format and must show: sequence numbers in columns 1-6, a `*` comment line in column 7, a `/` comment, a continuation line (`-` in column 7 continuing a literal), area A division/section/paragraph headers, area B statements, text after column 72 ignored, `IDENTIFICATION DIVISION`, `ENVIRONMENT DIVISION`, `DATA DIVISION` with `WORKING-STORAGE SECTION`, level 01/05/88 items with `PIC 9(4)V99`, `OCCURS`, `COPY`, a `PROCEDURE DIVISION` with `PERFORM ... UNTIL`, `EVALUATE ... WHEN`, `IF/ELSE/END-IF`, `MOVE`, `COMPUTE`, `DISPLAY`, `STOP RUN`. Add a second short fixture under `test/` (not the golden sample) for a copybook (`.cpy`, data items only) if the harness allows, otherwise cover copybook items in the main sample's WORKING-STORAGE. Free-format COBOL (`>>SOURCE FORMAT FREE`, no column rules): see the stop condition.

## Vetting and stop condition

Vet before shipping, in this order. (1) Build and load: if the wasm exceeds `MAX_GRAMMAR_BYTES` or misses the load deadline, STOP and block with the numbers. (2) Parse a real-code fixed-format sample of 60+ lines with sequence numbers in 1-6, a column-7 `*` comment, a `-` continuation of a literal, and text in 73-80: any ERROR/MISSING node, or a comment/continuation line coloured as code, means STOP and report the failing lines (do not hand-patch the grammar). (3) Parse a free-format program (`>>SOURCE FORMAT FREE`, statements starting in column 1, `*>` comments): upstream is a COBOL85, fixed-format-oriented grammar and may not support this. If it cannot, ship fixed format only if (1) and (2) pass, state the free-format gap in the close-out and in a comment in `extension.toml`, and say so plainly; do not claim free-format support. If (2) fails, ship nothing.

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
- `extension.toml`: `id = "tenmoku.grammar_cobol"`, `name = "COBOL syntax"`,
  `license` = the grammar's SPDX id, one `[[contributes.grammars]]` with
  `language = "cobol"`, the extensions, file names, `line_comment` /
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
- `test/sample.cbl`: 40-120 lines of idiomatic code in fixed format, as the notes say (sequence area, column-7 indicators, areas A and B, text past column 72); the tree must parse with no ERROR or
  MISSING node. Generate
  `test/sample.cbl.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh cobol`, then read it: every
  token class above is coloured and nothing is obviously wrong.
- Attribution: append one row for `cobol` to `THIRD_PARTY.md`'s "Grammars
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
- Change nothing outside `extensions/grammars/cobol/`, the one `cpy` row of `crates/fe-syntax/src/language.rs` (only if the notes say to remove it), and that appended
  row. If the module won't load (ABI, the table validator, a libc import the
  wasm stdlib lacks, over `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline),
  or a built-in already claims an extension, block the card with the exact
  error: fixing fe-syntax, the vendored tree-sitter or the build script is
  out of scope.

## Implementation notes

- Pinned upstream HEAD `550020ddf42ef9b718ad897868a9308d2afcda35` (package
  version 0.0.1). `parser.c`'s export is `tree_sitter_COBOL`, upper case, so
  `grammar = "COBOL"` and `wasm = "tree-sitter-COBOL.wasm"` (the loader keeps
  the file name's case). ABI 14.
- Size: the module is 13,892,827 bytes (13.2 MiB), under both the spec's
  16 MiB and the current `MAX_GRAMMAR_BYTES` (`20 << 20` in
  `crates/fe-syntax/src/runtime.rs`). It compiles in about 8 s.
- Load deadline, measured with a scratch test (deleted before committing)
  that calls `register_language` once in a fresh process under
  `GrammarDeadlines::DEFAULT` (10 s load) and parses `test/sample.cbl`. On
  this Linux host (12 cores, load average 13-20), with `--release` (the
  profile the app ships in): 1.37 s cold, then 0.95 s, 1.00 s, 1.01 s and
  1.05 s; the parse took 14-24 ms with no ERROR or MISSING node. In the
  unoptimized test profile the load fails with `Deadline { ..., deadline:
  10s }`; with the deadline raised it took 15.0 s and 16.2 s. That's
  Fortran's (T327) situation: a release build loads it well within the
  deadline, a debug build refuses it, and making debug builds faster is
  outside this card. `every_extension_highlights_its_sample` raises the
  load deadline to 120 s, so its pass doesn't show this.
- Vetting (2), fixed format: `test/sample.cbl` (74 lines) has sequence
  numbers in columns 1-6 on every line, `*` comment lines in column 7 (one of
  them inside a statement split over lines), a `/` comment line, a `-`
  continuation of a literal, text in columns 73-80 on 13 lines, area A
  headers and area B statements, an inline `*>` comment, and every construct
  the notes list. It parses with no ERROR or MISSING node. None of the
  comment lines, sequence numbers or columns 73-80 is coloured (golden:
  nothing on lines 4, 30, 37, 54 and 58, and no span starts before column 8
  or after column 72). The continuation line's literal is `string`.
- Why those are plain rather than `comment`: the external scanner reads the
  sequence area, comment lines, comment entries (`AUTHOR. ...`) and the text
  past column 72 with `advance(lexer, true)`, skipping them as whitespace, so
  their nodes (`comment`, `comment_entry`) are zero-width and nothing can
  colour them. For the same reason only the last line of a continued literal
  is in the `string` node: its first part (`"WEEKLY PAYROLL` on line 27) is
  plain. `*>` comments are real tokens and are `comment`.
- Keywords: the grammar keeps most keywords hidden (`MOVE`, `IF`, `PERFORM`,
  `PIC`, `VALUE`, `DIVISION`, `SECTION`, `PROGRAM-ID` ...), with no node of
  their own; about 230 others (`TO`, `END-IF`, `ROUNDED`, ...) are nodes and
  are `keyword`. The hidden ones are coloured through their statement or
  clause, listed from `grammar.json` (every visible rule with a hidden
  keyword token, directly or through hidden rules), captured as `keyword`
  only when it's on one line (`#not-match? "\n"`), its children coloured over
  it. A node over several lines also spans the sequence area, column 7, any
  comment line and the text past column 72 of the lines between, which would
  then be coloured as keywords, so it's left alone. The cost: a statement
  split over lines keeps its hidden keywords plain (line 57's `COMPUTE`, and
  `VALUE` on line 27), and so do the division and section headers of the
  data and procedure divisions (`IDENTIFICATION DIVISION`, `DATA DIVISION`,
  `WORKING-STORAGE SECTION`, `PROCEDURE DIVISION`, `PROGRAM-ID`), whose node
  is the whole division or section. Division and section nodes aren't in the
  list at all, so a `#not-match?` never reads a whole division's text. The
  spaces inside a one-line statement are `keyword` spans in the golden file;
  they're invisible.
- Names: paragraph headers (and procedure section headers, `SECTION` with
  them) are `function.definition`, `PERFORM`/`GO TO` targets `function`,
  program names and `COPY` books `module`, data names `variable`, 88-level
  condition names `constant`, level numbers `number`, PICTURE strings
  `type`, USAGE types (`COMP-3`, ...) `type.builtin`, figurative constants
  and `TRUE`/`FALSE` `constant.builtin`, intrinsic functions
  `function.builtin`.
- Vetting (3), free format: a `>>SOURCE FORMAT FREE` program with statements
  from column 1 and `*>` comments parses as one ERROR node over the whole
  file, with or without the directive: upstream is fixed-format only. Free
  format is not supported, and `extension.toml` says so in a comment.
- Copybooks: `.cpy` is claimed, and `language_name_for_path("x.cpy")` is
  `cobol` once it's registered (measured with the scratch test). The
  `("cpy", "python")` row in `crates/fe-syntax/src/language.rs` is in
  `ALIASES`, which only `injected_language` reads (injection names, Markdown
  fences, modelines); file-extension lookup reads `DEFS` and registered
  languages, so the row doesn't shadow `.cpy` and was left alone (a ```` ```cpy ````
  fence still means Python). But a copybook of data items alone, with no
  program around it, parses as an ERROR (the grammar's root is
  `repeat(program_definition)`), so it gets little colour; the harness
  requires an error-free sample, so there's no `test/sample.cpy`, and the
  copybook-style record (`WS-EMP-RECORD`, after `COPY EMPREC.`) is in the main
  sample's WORKING-STORAGE instead. `extension.toml` says so too.
- No `packs`, as the spec says (the registry generator warns for a language
  in no pack).
- `highlights.scm` is first-party (upstream ships only `queries/sample.scm`,
  which isn't a highlight query), and `injections.scm` is a comment. The
  provenance is in the "Grammars shipped as WebAssembly" row; the "Code
  copied or adapted" table covers only `crates/` and `kiln/` files.
