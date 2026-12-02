---
task_uid: "01m8t7xrqs9bg3c0kvmem00j0v"
task: "T505"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh cobol passes (the sample parses with no ERROR or MISSING node and matches its regenerated golden), and cargo nextest run -p fe-syntax --test wasm_parity passes"
    required: true
    manual: false
  - id: "C2"
    text: "In test/sample.cbl.golden every line of the sample has a comment span over its sequence area, N:1-7 (000100 to the last line, appended lines included)"
    required: true
    manual: false
  - id: "C3"
    text: "The column-7 comment lines 4, 30, 54 and 58 (*), 37 (/) and the appended D debugging line are each one comment span from column 7 to the end of the line, and carry no other span besides the sequence area"
    required: true
    manual: false
  - id: "C4"
    text: "The identification area (columns 73-80) is a comment span on lines 1, 2, 9, 16, 32-36, 38, 45 and 74 (PAYROLL1, CHG0042, EMPREC), and the AUTHOR comment entry on line 3 (ACCOUNTS PAYABLE TEAM.) is a comment span"
    required: true
    manual: false
  - id: "C5"
    text: "keyword spans cover IDENTIFICATION DIVISION (line 1), PROGRAM-ID (2), AUTHOR (3), ENVIRONMENT DIVISION (5), CONFIGURATION SECTION (6), DATA DIVISION (9), WORKING-STORAGE SECTION (10), PROCEDURE DIVISION (38), VALUE on line 27 and COMPUTE on lines 57 and 60; no keyword span in the golden is whitespace only"
    required: true
    manual: false
  - id: "C6"
    text: "The continued literal on lines 27-28 is one string span, 27:56-28:57"
    required: true
    manual: false
  - id: "C7"
    text: "Every span of the base golden other than keyword spans and the line 28 string keeps its highlight in the new golden (level numbers, data names, 88-level constants, PIC types, usage types, figurative constants, literals, paragraph names, COPY module, operators, punctuation, the *\u003e comment on line 46)"
    required: true
    manual: false
  - id: "C8"
    text: "grammar-source.toml lists the scanner.c and parser.c patches; the parser.c patch header gives the exact command that regenerates it; highlights.scm no longer has the one-line parent-node keyword list; both patches are described, upstream-ready, in docs/decisions/cobol-fixed-format-patches.md"
    required: true
    manual: false
---

# COBOL fixed-format highlighting: sequence and identification areas, column-7 comment and debug lines, comment entries, division and section headers and multi-line statement keywords coloured (extensions/grammars/cobol) (Mac T2262)

# COBOL fixed-format highlighting

User report: "the COBOL syntax highlighting is weak", with a screenshot of
`extensions/grammars/cobol/test/sample.cbl` in the dark theme. T2214 shipped
the grammar; its own `highlights.scm` header lists what stays plain. This card
fixes those gaps. Golden columns below are the golden file's (1-based, end
exclusive); line numbers are the current sample's.

## Why it's plain today (checked against the pinned source)

Upstream `yutaro-sakamoto/tree-sitter-cobol` at `550020dd…` is upstream HEAD;
no newer commit, no other maintained COBOL grammar (T2214 vetted the forks).

1. Grammar, not query: `src/scanner.c` lexes the sequence area
   (`_LINE_PREFIX_COMMENT`, columns 1-6), column-7 `*`/`/` lines
   (`_LINE_COMMENT`), the identification area (`_LINE_SUFFIX_COMMENT`,
   columns 73-80) and comment entries (`comment_entry`, the text after
   `AUTHOR.`) with `advance(lexer, true)`, i.e. as skipped whitespace, so
   every one of those tokens is zero width. `_LINE_COMMENT` is already
   aliased to `comment` (grammar.js `_LINE_COMMENT_ALIAS`, parser.c
   `ts_alias_sequences[1]`), so the existing `(comment) @comment` matches a
   zero-width node. `_LINE_PREFIX_COMMENT` and `_LINE_SUFFIX_COMMENT` are
   also hidden (`.visible = false` in `ts_symbol_metadata`), so no query can
   name them (`ts_language_symbol_for_name` skips hidden symbols).
2. Grammar, not query: division, section and paragraph keywords
   (`_IDENTIFICATION`, `_DIVISION`, `_SECTION`, `_WORKING_STORAGE`,
   `_PROGRAM_ID`, `_AUTHOR`, ...) and nearly every verb and clause keyword
   (`_MOVE`, `_COMPUTE`, `_PIC`, `_VALUE`, ...) are hidden terminals: about 450 of the 456
   hidden `_UPPER` terminals in parser.c. The query colours them through
   their parent node, only when that node is on one line, so a division or
   section header (whose node is the whole division) and any statement split
   over lines (`COMPUTE` on lines 57 and 60, `VALUE` on line 27) stay plain,
   and the gaps between keywords get `keyword` spans of bare spaces
   (golden `7:24-25 keyword " "`).
3. Grammar: the continued literal (lines 27-28). `_multiline_string` reads
   the first line's part, then skips to the next line; a skip after content
   resets the token start (`ts_lexer__advance`), so only line 28's part is
   the `string` node.
4. Grammar: a `D` (debugging line) in column 7 isn't handled: the scanner
   skips the indicator and the line parses as code.
5. Not a gap: data names are already `@variable`; themes draw `variable`
   near the foreground colour by design (T2118 owns colour distinction).

## The fix: two patches plus the query

Use the patch mechanism in `extensions/grammars/README.md` ("Patching a
grammar's source"): `patches = [...]` in `grammar-source.toml`, each a
`git diff` from the source root with a header saying what it does. Only
`parser.c` and `scanner.c` are compiled, so grammar.js changes don't take
effect: patch those two files, don't regenerate.

- `scanner.c` patch:
  - Sequence area, column-7 comment lines and the identification area are
    consumed with `advance(lexer, false)` so the tokens have width; the
    sequence-area loop stops at `\n` (a line shorter than 6 columns must not
    eat the next line).
  - `D`/`d` in column 7 is a comment line, like `*` and `/` (it compiles
    only `WITH DEBUGGING MODE`).
  - `start_with_word` keeps skipping the leading blanks but consumes the
    entry's text without skipping, so `comment_entry` covers it up to
    column 72.
  - `_multiline_string` doesn't skip once it has read content, so one
    `string` token runs from the opening quote on the first line to the
    closing quote on the last. The identification area of the first line and
    the sequence area and indicator of the continuation inside it are then
    part of that string: accepted, and said in the query header.
- `parser.c` patch: `.visible = true` in `ts_symbol_metadata` for
  `_LINE_PREFIX_COMMENT`, `_LINE_SUFFIX_COMMENT` and every hidden keyword
  terminal (a symbol below `TOKEN_COUNT` whose grammar.js rule is a
  case-insensitive keyword regex; not `_WORD`, `_LEVEL_NUMBER_WORD`,
  `_LEVEL88_NUMBER_WORD` or `_WHITE_SPACES`). Rename the two area tokens in
  `ts_symbol_names` to `sequence_area` and `identification_area`; keyword
  tokens keep their names. Generate the patch with a small script and put
  the exact command in the patch header, so a reviewer can regenerate it and
  diff.
- `highlights.scm`: capture the keyword tokens directly as `@keyword` and
  delete the one-line parent-node list and its `#not-match? "\n"` predicate;
  `(sequence_area)`, `(identification_area)` and `(comment_entry)` as
  `@comment`; keep every other existing capture. Rewrite the header's
  "stays plain" paragraph to say what's coloured now and the continued
  literal limit.
- `test/sample.cbl`: append (after line 74, so the numbers here hold) a `D`
  debugging line and one more paragraph line if useful. Regenerate the
  golden with `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh cobol` and read
  it.
- `extension.toml`: update the comment if what it says about columns changes.
- Record both patches in `docs/decisions/cobol-fixed-format-patches.md`
  (`luau-scanner-realloc.md` is the model), with a short upstream-ready
  description.

Fast loop without cargo: link `parser.c`/`scanner.c` with Homebrew
`libtree-sitter` in a small C harness to dump the tree and run the query
(see other grammar cards), then the build script for the real check.

## Stop conditions

- If the wasm module stops loading (the table validator in
  `vendor/tree-sitter/src/wasm_store.c`, ABI, size, load deadline) because
  of the visibility flips, block with the exact error. Changing fe-syntax,
  the vendored tree-sitter or the build script is out of scope.
- If the sample gains an `ERROR` or `MISSING` node that the patches cause and
  you can't fix inside the two patches, block with the lines.
- Free format and bare copybooks (a `.cpy` of data items alone) stay
  unsupported: they need grammar.js changes and a regenerated parser.

## Implementation notes

- Reused: the patch mechanism of `scripts/build-grammar-wasm.sh`
  (`extensions/grammars/README.md`), the decision record shape of
  `docs/decisions/luau-scanner-realloc.md`, and the golden check
  (`crates/fe-syntax/tests/wasm_parity.rs`). Nothing new in a shared crate.
- The generator of `parser-visible-tokens.patch` is a Python block in
  `docs/decisions/cobol-fixed-format-patches.md` ("The generator"): a grammar
  directory may hold only the files it ships, and `scripts/` is outside this
  card's scope. It picks 446 keyword tokens (the rule is in its docstring)
  and, with `--names`, prints the keyword list in `highlights.scm`.
- The keyword-token pattern is first in `highlights.scm`: fe-syntax keeps the
  highest-precedence capture of a range (`highlight::flatten`), so a visible
  wrapper with the token's range, such as `(COMP_3)` or `(ZERO)`, keeps its
  own colour.
- Golden spans merge where neighbours share a highlight, so a comment line
  reads as one span from column 1 (`4:1-73 comment "000400* ..."`): the
  sequence area (1-7) and the line comment (7 to the end) together, no other
  span on the line (C2, C3). Line 28's sequence area is inside the continued
  literal's string span (27:56-28:57, C6), as the spec accepts; it's the one
  line with no span starting at column 1.
- Carried T484 F1: paragraph and section headers keep the newline guard
  (their name is the hidden `_WORD`, which the spec keeps hidden, so a split
  header's name stays plain rather than colouring the comment between). The
  `(eq)`...`(ge)` node captures are gone: a relational operator is its
  keyword tokens or its symbol, so nothing between its words is coloured. The
  sample's appended lines 76-81 cover both splits.
- The scanner patch also stops a comment entry at column 72, not 71 (the
  last column of area B), and ends it at its last non-blank character.
