---
task_uid: "01ma3sq8bs3x4jhh1zfvnt468n"
task: "T938"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "test/sample.asm opens with a ; comment block and a blank line, and its golden has no ERROR-coloured or missing captures in that region; GRAMMAR_LANGUAGES=asm scripts/build-grammar-wasm.sh passes"
    required: true
    manual: false
  - id: "C2"
    text: "a file whose first line is blank, and one whose first line is a /* */ block comment, parse with no ERROR node (checked in the patch's own test or the parity sample)"
    required: true
    manual: false
---

# Assembly files that open with a comment or blank line parse without an ERROR (tree-sitter-asm allows newlines only between items) (Mac T2574)

## Problem

USER report 12-18. extensions/grammars/asm/test/sample.asm's own header says it: "tree-sitter-asm allows a
newline only between items, so a blank or comment first line parses as an ERROR. Most real assembly opens
that way". A file that starts with a comment block or a blank line, which is most hand-written assembly,
parses with an ERROR at its start.

## Change

1. Find the cause. Parse a two-line file (`; header` then `mov rax, 1`) and a blank-first-line file with
   the asm wasm module, and with stock tree-sitter's CLI at the pinned rev. If stock parses them, the cause
   is fe-syntax's patched accept rule (vendor/tree-sitter/src/parser.c, T235/T1298: a non-terminal extra
   that rules also use): stop and ask the lead for a respec, as that fix is outside this scope.
2. If it is the grammar: check upstream (https://github.com/RubixDev/tree-sitter-asm) for a later commit
   that fixes it; if one exists, move `rev` in grammar-source.toml to it and recheck the golden.
3. Otherwise patch it as jsonnet does (`patches = [...]` in grammar-source.toml, a `.patch` file beside it,
   a comment saying when to drop it): change grammar.js so the program allows leading newlines (and
   trailing ones), regenerate parser.c with the tree-sitter CLI version the repo pins for grammar work,
   and ship the patch against the pinned rev. Record the upstream issue text in the patch header; the lead
   files it upstream.
4. Make test/sample.asm open with a `;` comment block and a blank line, as real files do, drop the
   "cannot do" paragraph, and regenerate the golden.

## Implementation notes

- The cause is the grammar: stock tree-sitter 0.27.0 at the pinned rev reports (MISSING word) for a `;`
  comment, a blank line or a `/* */` comment first. Upstream has no commit after the pin.
- `leading-newlines.patch` changes `program` and regenerates with `generate --abi 14` (CLI 0.27.0). Its
  `test/corpus/leading_newlines.test` covers the blank-line, block-comment, line-comment and
  comment-only cases; `tree-sitter test` on the patched source passed 40 of 40.
- T937 F1: `w31` is no longer a register. `x31` stays one (RISC-V), and zero-padded names such as `x00`
  never matched; the sample now shows `w30` against `w31` and `x00`.
- Reused: the `patches` mechanism of scripts/build-grammar-wasm.sh (as jsonnet) and the wasm_parity test.
