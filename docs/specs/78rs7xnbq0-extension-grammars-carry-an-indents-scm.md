---
task_uid: "01m9cc2dnndgr6rq78rs7xnbq0"
task: "T464"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "An optional indents key in [[contributes.grammars]] reaches indent.rs through GrammarSpec: suggest_indent uses a registered wasm language query, and a language without one still gets None"
    required: true
    manual: false
  - id: "C2"
    text: "An extension indents.scm that does not compile or uses an unknown capture or predicate registers the language without indents and logs the extension id, with no panic (tested)"
    required: true
    manual: false
---

# Extension grammars carry an indents.scm into indent.rs: an optional indents key in [[contributes.grammars]] through GrammarSpec, and a bad query logged, not a panic (T2265 part A) (Mac T2403)

Part A of T2265's split (lead, 12-09). Do only this part: the indents key in config.rs ExtensionGrammar, a GrammarSpec field, the language.rs entry, the indent.rs fallback to a registered wasm language's indents query, and a bad query logged (extension id) instead of panicking. Test it with a fixture query in a new crates/fe-syntax/tests file; Verse's own indents.scm is part C (T2265), and install/registry/pack/docs are part B. Out-of-scope GrammarSpec literals use ..default(), so the new field needs no further scope.

The original spec follows for context.

# Let first-party WebAssembly grammars ship an indents.scm, with Verse's first

User request (Verse support), low priority. This follows the Verse grammar
card it depends on.

Indent on Enter comes from `crates/fe-syntax/src/indent.rs`. That file
holds a fixed table, `QUERIES`, of twelve built-in languages' `include_str!`
indent queries. A language registered from a wasm extension has none:
`suggest_indent` returns None and the editor copies the previous row's
indentation. Verse, like Python, opens blocks with `:` and indentation as well
as with braces, so copying the indentation is wrong after every `if (…):`,
`F():void =`, `class:` or `race:`.

Nothing lets an extension supply indent rules today. `ExtensionGrammar`
(`crates/fastedit/src/config.rs`) is `deny_unknown_fields`, with no
`indents` key. `fe_syntax::GrammarSpec` (`crates/fe-syntax/src/runtime.rs`)
has no field for it. The installer's `allowed_name`
(`crates/fastedit/src/grammar_install.rs`) refuses any other file name.
The registry generator (`crates/fe-registry/src/grammars.rs`),
`scripts/package-language-pack.sh` and `wasm_parity.rs`'s
`every_extension_is_well_formed` each know only `highlights.scm` and
`injections.scm`.

## What to build

1. An optional `indents = "indents.scm"` key on `[[contributes.grammars]]`.
   It is carried through `GrammarSpec` to the registry entry, the way the
   comment tokens are (docs/decisions/bc79fzdjwh-grammar-comment-tokens.md:
   things that change when a grammar is registered again live on the entry,
   not on the `Language`).
2. `indent.rs` falls back to a registered language's query when `QUERIES`
   has no built-in one. It uses the same captures and properties
   (`@indent.begin/end/branch/dedent/auto/ignore/zero`, `indent.immediate`,
   `indent.start_at_same_line`), the same bracket handling, and the same
   walk. A built-in panics on a bad query because that is our bug. An
   extension's bad query (compile error, unknown capture or predicate) must
   not panic: register the language without indents and log the error
   with the extension ID, as a bad comment token is.
3. The query travels everywhere the others do. That means the installer's
   allowed names, the registry generator's file list and its tests, the
   language pack script, `fe-language-gallery`'s sources, and
   `every_extension_is_well_formed`. There, `indents.scm` is optional, but
   if `extension.toml` names it, it must exist and compile against the
   module with only known captures.
4. Compatibility, which must be decided before writing code. Apps already
   released (0.2.5, 0.4.0-preview.1) refuse a registry entry with a file
   `allowed_name` doesn't know, and refuse a manifest with an unknown key.
   Publishing Verse with an `indents.scm` must not stop those apps
   installing Verse, or any other language. Choose a mechanism and record it
   in a `docs/decisions/` file. Options: the index offers older apps an
   artifact without indents, or the indents ride in a way older parsers
   ignore. Don't change the registry signing key or the index URL.
5. Verse's `extensions/grammars/verse/indents.scm`, adapted from upstream's
   `tree-sitter-verse/queries/indents.scm`
   (PedroSansM/nvim-verse.nvim, at the commit `grammar-source.toml` pins,
   MIT). Rewrite it for indent.rs's semantics (its module comment lists
   where they differ from nvim-treesitter). The header gives the source,
   commit, licence and changes. If the Verse card fell back to
   taku25/tree-sitter-verse, write the query against that grammar's nodes and
   say so. Add `indents = "indents.scm"` to `verse/extension.toml`.
6. `extensions/grammars/README.md`: add `indents.scm` to the file table as
   optional, with a short "The queries" paragraph on what it may capture.

## Verse indent behaviour to cover (tests)

Put these in a test under `crates/fe-syntax/tests/` that registers the built
Verse wasm, as `wasm_parity.rs` does, and calls
`suggest_indent`/`closer_outdents`:

- A row after `F()<suspends>:void =`, `if (X := Arr[0]):`, `for (I := 0..9):`,
  `loop:`, `block:`, `race:`, `sync:`, `spawn:` and `Thing := class(parent):`
  is one level in. Check each when the body is still empty (the tree has an
  ERROR or MISSING there) and when it has rows.
- A blank row after the last statement of an indented block keeps the
  block's level. A finished one-row statement doesn't indent the next row.
- After `{` the next row is one level in, and a row starting `}` lines up
  with the opener's row. The same holds for `(`, `[` and the closers.
- `else:` / `else if (…):` line up with their `if`.
- Rows inside a `<# … #>` block comment over several lines, and inside a
  `<#>` indented comment, keep the previous row's indentation (`@indent.auto`).
- A language with no `indents.scm` behaves as before: `suggest_indent` is
  None.

## Scope notes

The globs cover the files named above and their tests. If the
compatibility mechanism needs a file outside them, such as the app's index
reader or a workflow, stop and say which. Don't widen scope silently.
`THIRD_PARTY.md` needs no new row when the query comes from the repository
and commit the Verse row already credits. Otherwise append one
(shared_append_only).

## Implementation notes

- `GrammarSpec::indents` (runtime.rs) is compiled at registration into
  `indent::Rules` (the indents query plus the grammar's injections query)
  and kept on the registry entry beside the comment tokens, not on the
  `Language`: registering the same grammar with another query keeps the
  language and swaps the rules. `runtime::indent_rules` only answers for
  the `Language` the entry holds, so a tree from a grammar since replaced
  gets no suggestion rather than a query compiled for other node ids.
- indent.rs: the built-ins' `IndentQuery` now lazily builds the same
  `Rules` (one `OnceLock<Arc<Rules>>` instead of two locks), and
  `Indents::new` takes a registered language's rules from the registry
  only (by `Language::wasm`, not by name), so a wasm `cpp` in a build
  without the `cpp` feature never gets the built-in C++ query (review 1 F1). The capture and predicate checks moved into `Compiled::new`,
  which returns a `QueryError` (kind `Capture` / `Predicate`, positioned at
  the first use) instead of panicking; built-ins still panic on it.
  `#is?` / `#is-not?`, which tree-sitter leaves to the caller as property
  predicates and no rule uses, are refused the same way (review 1 F2).
- A bad extension query doesn't refuse the grammar: the new
  `fe_syntax::register_language_reporting(spec, left_out)` hands the error
  to the caller once the language is published. `register_language` wraps
  it and logs. config.rs's new `register_grammar` uses it and words both
  the refusal and the left-out indents with the extension ID. An indents
  file that can't be read still refuses the grammar, as any file does
  (config.rs already refuses a missing one when resolving paths).
- language.rs: `QueryKind::Indents`, so runtime.rs's new `query_error`
  (shared by the highlights/injections refusal and the indents report)
  names the right file.
- Reused: the JSON wasm fixture and `queries/indents/json.scm` (registered
  from its own path, no copy), and the built-in JSON language as the
  parity reference. The new test file needed no scratch directory, so it
  doesn't add a fifth copy of the `Scratch` helper
  (runtime_grammar.rs:61, wasm_accepted_stack.rs:151,
  wasm_empty_eof_state.rs:109, wasm_table_validation.rs:398); those copies
  could share a fe-syntax test-support module in a follow-up. The config.rs
  test collects warnings through `register_grammar`'s sink rather than
  adding another `log::Log` capture (fe-lsp, fe-workbench, fe-config and
  fe-dap each have their own).
- Tests: `crates/fe-syntax/tests/runtime_grammar_indents.rs` (C1, C2) and
  `config::tests::a_bad_indents_query_is_reported_with_its_extension`
  (C1's manifest key, C2's extension ID).
