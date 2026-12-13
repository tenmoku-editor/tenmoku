---
task_uid: "01m9rqj61q48pjwfes837ahfrn"
task: "T2502"
rev: 3
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2215

Findings of the review of T2215 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-language-gallery/src/lib.rs:453: Filtered runs incompletely load injection dependencies and silently discard their failures. Registration considers only displayed wasm languages and one level of parity_needs; native Markdown's Mermaid fence is never registered under --lang markdown. Furthermore, with Blade built but php_only absent, --lang blade --check can succeed: the dependency's NoModule result is never attached to Blade, whose host grammar still produces highlights.
  fix: Resolve dependencies for every selected sample, including native samples and transitive dependencies, and propagate dependency-loading failures to the affected card and --check. Add coverage for filtered native injections and missing wasm dependencies.
  instances: crates/fe-language-gallery/src/lib.rs:453, crates/fe-language-gallery/src/lib.rs:459, crates/fe-language-gallery/src/lib.rs:394

- F2 medium crates/fe-language-gallery/src/lib.rs:319: Built-in languages without extension directories receive only their first extension, no file names, and no licence or source. Consequently, native cards omit required metadata and filtering misses supported names such as Python's .pyi and JavaScript's .jsx. The implementation notes acknowledge this limitation, but it leaves the manifest/card requirements incomplete.
  fix: Expose or reuse the complete built-in language metadata and populate extensions, file names, licence and source for native entries. Test representative secondary extensions and filename-based languages.
  instances: crates/fe-language-gallery/src/lib.rs:319, crates/fe-language-gallery/src/lib.rs:344, crates/fe-language-gallery/src/lib.rs:345

- F3 medium crates/fe-language-gallery/src/lib.rs:287: language_names() includes runtime-registered grammars, not just built-ins. After generate registers wasm grammars, a subsequent collect/generate in the same process classifies them as native. This changes chips, display names and potentially sample selection between identical calls, and bypasses wasm registration handling.
  fix: Determine native membership independently of the mutable runtime registry, and add a regression covering two generations after a wasm grammar has been registered.
  instances: crates/fe-language-gallery/src/lib.rs:287

- F4 low crates/fe-language-gallery/tests/it.rs:18: The stub's purported valid PNG is malformed: IDAT declares 13 data bytes although its compressed payload occupies 10, causing an invalid CRC and misaligned IEND chunk. The test only compares output against the same malformed bytes, so passing evidence does not establish the valid-PNG fixture required by the spec.
  fix: Replace the fixture with a valid tiny PNG and verify that it decodes successfully.
  instances: crates/fe-language-gallery/tests/it.rs:18, crates/fe-language-gallery/tests/it.rs:92

## Implementation notes

- **F1** (`src/dependencies.rs`). Each card with a sample gets its grammar's
  `parity_needs`, transitively, and a Markdown sample its fences' grammars,
  by name or extension; each that doesn't register is a problem on that card.
  `--lang markdown` without built modules now reports `no-module` for Mermaid.
- **F2, licence and source** come from `THIRD_PARTY.md`'s grammar table. CSV
  and TSV, our own grammar, have no source link. A change to `THIRD_PARTY.md`
  alone doesn't select this crate in `scripts/ci-test-affected.sh` (out of
  scope; same `data_readers` follow-up as `extensions/grammars/`).
- **F2, extensions and file names** come from the new
  `Language::extensions()` and `file_names()`, for every native card, those
  with an extension directory included (their licence and source are now the
  built-in crate's too).
- **F3** uses the new `fe_syntax::built_in_language_names()`.
- **Carried T2271 F1: not done.** `language.rs`'s `wildcard_match` should use
  `associations::matches` (`crates/fe-syntax/src/associations.rs:374`), through
  a `pub(crate)` helper there; `associations.rs` is outside this scope.
- **Reused.** fe-syntax's `register_language`, `fence_language` and `Syntax`,
  its `tree-sitter-json.wasm` test fixture, and `Sources::extension`.
