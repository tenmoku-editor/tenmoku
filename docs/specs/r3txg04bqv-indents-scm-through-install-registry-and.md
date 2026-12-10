---
task_uid: "01m9cbv8rj20jh2vr3txg04bqv"
task: "T2404"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "The installer, registry generator, language pack script and every_extension_is_well_formed accept and carry indents.scm; a named but missing or non-compiling indents.scm fails the well-formed check"
    required: true
    manual: false
  - id: "C2"
    text: "A docs/decisions record gives the compatibility mechanism, and an app from before this change still installs every language, verse included (tested against the index form it reads)"
    required: true
    manual: false
  - id: "C3"
    text: "extensions/grammars/README.md documents indents.scm as optional, with what it may capture"
    required: true
    manual: false
---

# indents.scm through install, registry and language packs without breaking older apps, documented as optional (T2265 part B)

Part B of T2265's split (lead, 12-09), after part A. Do only this part: carry indents.scm through the installer (allowed_name in grammar_install), the registry generator (fe-registry grammars.rs and its tests), scripts/package-language-pack.sh, the language gallery sources.rs and every_extension_is_well_formed, with a docs/decisions record of the compatibility mechanism (an app from before this change still installs every language), and document indents.scm as optional in extensions/grammars/README.md. Verse's own indents.scm is part C (T2265).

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

- Compatibility mechanism (C2): `docs/decisions/r3txg04bqv-indents-in-the-registry.md`.
  Released apps (0.3.0 to 0.4.0-preview.5) parse every index type
  `deny_unknown_fields`, so no key can be added to an entry. A language
  naming `indents` gets two entries in the same schema 1 index: its own,
  byte for byte the artifact it had without the query (manifest line left
  out, same tag), and a claim-less, pack-less `<language>.indents` entry with
  the query, which released apps never offer. `Catalog::new` puts the indents
  entry in the language's place (`Index::resolve_indents`). Schema, signing
  key and index URL are unchanged. The publish script (rev 3, review F1)
  takes a `<language>.indents` release's source notes from its language. v0.2.5 already
  refuses the live index (its `Index` predates `plugins`, T1709): recorded,
  not changed.
- Language pack tarballs carry the full artifact (query and key); a released
  app unpacking one refuses that language's manifest and can install it
  online. Recorded in the decision.
- Reused: fe-registry's test `Fixture` (a new `indents` method), the install
  tests' `fixture_files`/`entry`/`catalog`/`loader`/`registers` and fe-syntax's
  `queries/indents/json.scm` for the end-to-end install test, the per-pack
  test's fixture (`WITH_INDENTS`).
- Carried T2136 F14: `tie_tests` in grammar_registry.rs now builds its
  entries with `grammar_install_index_tests::entry`/`engine` (made
  `pub(crate)`). `grammar_registry_tests.rs:37` (`engine`) and `:46`
  (`language`) remain a copy of the same fixture; that file is outside this
  task's scope, so it should move onto `grammar_install_index_tests::entry`
  in a follow-up.
- `language_pack.rs`'s expected files follow a manifest's `indents`, so
  Verse's query (part C) doesn't break it.
- Rev 2 (wasm_parity.rs in scope): `every_extension_is_well_formed` checks an
  `indents.scm` by its text (`check_indents`: named exactly when present, as
  `"indents.scm"`, only indent.rs's captures or `_` ones); the ignored module
  check registers each module with its `indents.scm` (`load_dir`, through
  `register_language_reporting`) and fails a query that's left out. The
  split is recorded in the decision. `INDENT_CAPTURES` repeats indent.rs's
  private capture list as text, as the accepted proposal says; the compile
  check uses indent.rs's own.
- Review round 1: F1, `publish-grammar-registry.sh`'s `notes` looked for
  `extensions/grammars/<language>.indents/`; it now strips `.indents`, and the
  publish fixture's ruby has an `indents.scm`. F2, `package-language-pack.sh`
  read `indents` only as `indents = "..."` at the line start; `indents_of`
  now takes any spacing, either quote and a trailing comment, and fails on a
  line it can't read.
