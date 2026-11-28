---
task_uid: "01m8hjardjtqzeprtfcxn51vy1"
task: "T770"
rev: 2
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "The pinned scanner.c line 436 calls ts_realloc(name, ...) and drops the result. The build applies a small patch kept in extensions/grammars/luau/ (named in grammar-source.toml) to the fetched src/scanner.c so the result is assigned (name = ts_realloc(...)); scripts/build-grammar-wasm.sh fails with a clear error if a listed patch does not apply, and grammars without patches build byte-identically to today. The mechanism is documented in extensions/grammars/README.md"
    required: true
    manual: false
  - id: "C2"
    text: "extensions/grammars/luau/test/sample.luau gains one line using a name longer than 255 bytes (and one over 512, so the buffer grows twice); the golden is regenerated, the host tree has no ERROR or MISSING node, and the name is coloured"
    required: true
    manual: false
  - id: "C3"
    text: "docs/decisions/luau-scanner-realloc.md records the upstream bug (pinned commit, the exact scanner.c lines, the one-line fix) ready to report to the grammar repo"
    required: true
    manual: false
  - id: "C4"
    text: "scripts/build-grammar-wasm.sh luau passes, and cargo nextest run -p fe-syntax --test wasm_parity passes"
    required: true
    manual: false
---

# Luau grammar: patch the pinned external scanner so a name over 255 bytes keeps realloc's result (helium review F1 of Mac T2140; upstream polychromatist/tree-sitter-luau 71b03e6 src/scanner.c:436) (Mac T2180)

## Implementation notes

- Scope was respecced to add `crates/fe-syntax/tests/wasm_parity.rs`:
  `every_extension_is_well_formed` refused both the patch file C1 puts in the
  language's directory and the `patches` key naming it.
- The patch assigns `ts_realloc`'s result and also checks it (T757 F1:
  "retains and checks"): the wasm scanner allocator returns `NULL` past a
  4 MiB heap. On `NULL` it frees the old buffer and returns `false`, as for
  any name that isn't a keyword.
- Reused the script's `strings`, `field`, `die` and the parity test's
  `value_in`, `strings`, `is_name` and `Root` fixtures. Nothing else applied
  patches to fetched sources.
- Follow-up, outside this scope: `scripts/publish-grammar-registry.sh`'s
  release notes (`notes`) name the pinned commit but not that it's patched;
  `THIRD_PARTY.md`'s luau row likewise.
- Separate upstream bug seen while checking, present with and without the
  patch and not fixed here: a name that is a keyword followed by a digit
  (`end2 = 3`, `local end2 = 3`, `if1 = 2`) parses with errors, since
  `process_name` stops at the first digit and tests what came before as a
  keyword (`scanner.c`, `is_invalid_luau_name_character`). `x2`, `iff` and
  `end_of` parse. Worth a follow-up card and an upstream report.
