---
task_uid: "01m8t7fp0e4zmftdd1da8dysbs"
task: "T2265"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Verse indent tests in crates/fe-syntax/tests pass: colon blocks (empty and with rows), braces and brackets with their closers, else and else if lining up with if, a blank row after a block, and comment rows keeping their indentation. Out of scope, moved to T2475: an else after an indented comment or a comment row between it and its if (review F5), and the nested incomplete else (F2)"
    required: true
    manual: false
---

# Verse ships an indents.scm: indent on Enter in .verse files for colon blocks, braces and brackets, and else lining up with if (T2265 part C)

Part C of this card split (lead, 12-09), after T2403 (part A: indents key, GrammarSpec, indent.rs fallback) and T2404 (part B: install, registry, packs, decision, README). Do only this part: Verse own indents.scm under extensions/grammars/verse/** and the Verse indent tests in crates/fe-syntax/tests.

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

## Out of scope (lead respec 12-10, review round 2 F2)

An `else` / `else if` with no body yet inside a NESTED `if` parses as one flat ERROR starting above the inner `if`, and `closer_outdents` can only answer with an ancestor's start row, so no Verse query can name the right row. Fixing it needs a new capability in `crates/fe-syntax/src/indent.rs`, which is T2475 (depends on this card). This card is not judged on that case; the top-level incomplete `else` it already handles stays required. Scope narrowed to the test files this lane touched, so other fe-syntax test cards can run alongside.

## Implementation notes

- `extensions/grammars/verse/indents.scm`, named in `extension.toml`. Its
  header lists the changes from upstream, whose repository and commit the
  Verse row of `THIRD_PARTY.md` already credits, so no new row.
- `crates/fe-syntax/tests/verse_indents.rs` is ignored, as `wasm_parity.rs`'s
  module test is, since the gate has no wasi-sdk and the module isn't
  committed. Run `scripts/build-grammar-wasm.sh verse`, then
  `cargo test -p fe-syntax --test verse_indents -- --ignored`.
  `.github/workflows/grammars.yml` doesn't run it (out of scope).
- Shared test support: `tests/support/extension_module.rs` (was
  `embedded_regions.rs`'s `load`) and `tests/support/new_row.rs` (was a copy
  each in `indent_open_in_error.rs` and `lua_loop_indent.rs`).
- Limit: an `else` with no body yet, typed inside the body of a *nested*
  `if`, is left where it is. The whole function parses as one flat error with
  no node for the `if`, and `closer_outdents` (`crates/fe-syntax/src/indent.rs`)
  can only answer with the start row of a node around the `else`, so no query
  can name the `if`'s row. Marking it would line it up with the function's
  header. Handling it needs `indent.rs`, which is T2475. A
  top-level `if` (its body may open any block but another `if`) and any
  `else` with a body row are handled.
- Limit: a query can't search a flat error for an `if` node, so the
  pattern reads its text, skipping strings, characters and comments. An `if`
  among the lines of a `<#>` indented comment still counts, which leaves the
  `else` where it is. That case (review F5) is T2475's, with F2.
- Review round 2's F3: its test text has the `else` on row 4 (row 3 is the
  comment), so the test inspects row 4; it now asserts the suggestion too.
