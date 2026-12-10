# indents.scm in the grammar registry, without breaking released apps (T2404)

Part B of T2265. Part A (T2403) gave `[[contributes.grammars]]` an optional
`indents = "indents.scm"` that the app compiles into indent.rs's rules. This
part carries the file through the installer, the registry generator, the
language pack script and the gallery, and decides how a published language
with an `indents.scm` stays installable by apps released before it.

## What released apps refuse

Checked at the tags v0.3.0, v0.4.0-preview.1 and v0.4.0-preview.5:

- **The index.** Every type `Index::parse` reads (`Index`, `Pack`,
  `Language`, `Engine`, `FileEntry` in `crates/fe-registry/src/grammars.rs`)
  is `deny_unknown_fields`, and the app parses the whole index at once
  (`grammar_registry.rs`'s `verify_index`). A new key on a language's entry
  doesn't make that one language unreadable: it makes the app refuse the
  whole index and keep its cached one.
- **The entry's files.** `allowed_name` (`grammar_install.rs`) takes only
  `extension.toml`, `highlights.scm`, `injections.scm`, `LICENSE`,
  `LICENSE-*`, `NOTICE` and the one wasm. An entry listing `indents.scm` is
  refused before anything is fetched.
- **The manifest.** `ExtensionGrammar` (`config.rs`) is `deny_unknown_fields`,
  so a manifest with `indents` doesn't load, whether it came from the index or
  a tarball.
- **The extension API** is 1.1 in all of them and in this app: there's no
  version to tell a manifest using `indents` from one that doesn't.

v0.2.5 refuses the live index already, for an older reason: its `Index` has
no `plugins` key, which the published index has had since T1709 (11-20). It
keeps whatever index it cached before then. Nothing here changes that.

## Options

1. **A key on the entry** (say `indents: FileEntry`): every released app
   refuses the whole index. Ruled out.
2. **A second index** (schema 2, or the same types with more keys) at another
   URL, signed too, that new apps read: changes which URL the app reads, needs
   a second signature in the publish workflow and a second cache, and the
   spec rules out changing the index URL. Kept as the way to go once schema 1
   apps no longer matter (below).
3. **Bump the extension API to 1.2** for manifests with `indents`: released
   apps would drop such a language from their catalog entirely (they refuse
   an entry with a higher API), so they couldn't install Verse at all.
4. **Two entries in the same index (chosen).** What released apps read
   doesn't change; the indents ride in an entry they never offer.

## The mechanism

For a language whose `extension.toml` names `indents`, `fe_registry::grammars::generate`
writes two entries:

- **`<language>`**: the artifact without the query, and with the manifest's
  lines setting `indents` left out. It's byte for byte what the generator made
  before the key was added (when the key is one line, as the README says to
  write it), so its digest and tag don't change and no release is made for it:
  released apps go on installing the release they already install. The
  generator refuses a manifest where leaving those lines out changes more of
  the TOML than that key.
- **`<language>.indents`** (`INDENTS_SUFFIX`): the artifact as the directory
  has it, `indents.scm` and the key included, in a release of its own tag
  (`<language>.indents-<digest>`). Its name, version, licence and engine are
  the language's; it claims no extension, file name or shebang, and is in no
  pack. `Index::check` refuses an indents entry that claims anything, lists a
  pack, or has no language entry beside it, and the generator refuses a
  language directory named `*.indents`.

**Released apps never offer the indents entry.** It parses (the same schema 1
types, the same keys), it passes their `Index::check` (its tag is its key's),
and their engine check (it's the language's engine). But an app offers an
entry only for a file it claims: `offer_for` in
`fe-workbench/src/grammar_prompt.rs` goes through `Catalog::language_to_offer`,
which matches file names, extensions and shebangs, or through a content sniff
for an extension two languages share (`fe_syntax`'s `m_file_missing_language`,
later `sniffed_missing_language`), which names one of a fixed pair such as
`objc` and `matlab`. Packs list only the language's own key
(`pack_offer`). An entry claiming nothing is installed only as an
injection-only language another language's `injections.scm` names
(`injected_languages`), and no query names `x.indents`. So released apps see
exactly the languages they saw before, Verse included, from the same entries.

**This app takes the indents entry in the language's place.**
`Catalog::new` drops what its engine refuses, then calls
`Index::resolve_indents`: each language with an indents entry takes that
entry's version, tag, digest, engine and files, and keeps its own key, name,
claims and packs; every indents entry is removed. The offer, its size and
SHA-256, and the install all come from the indents artifact, and
`allowed_name` now takes `indents.scm`. If the indents entry were refused by
the engine and the language's own weren't, the app would install the own one,
without indents; an indents entry whose language is gone is dropped.

Nothing else changes: the schema stays 1, and the signing key and the index
URL are the same. `scripts/publish-grammar-registry.sh` publishes the extra
`languages/<language>.indents/` directory as its own release, as it does any
language (its tag check, `^[a-z0-9][a-z0-9._-]*$`, takes the dot), with two
differences: its release notes take the source pin from the language's
`grammar-source.toml`, since `<language>.indents` has no directory of its own
under `extensions/grammars/`, and its title ends "with indents.scm".

## Checking a first-party indents.scm

`crates/fe-syntax/tests/wasm_parity.rs` splits the check in two (agreed with
the lead, 12-10), because `every_extension_is_well_formed` runs on every gate
without the modules (the gate has no wasi-sdk, and modules aren't committed):

- **`every_extension_is_well_formed`, by the text** (`check_indents`): a
  manifest naming `indents` names `"indents.scm"`, the directory has it, a
  directory with it names it, and its captures are only indent.rs's seven
  (`@indent.begin`, `.end`, `.branch`, `.dedent`, `.auto`, `.ignore`,
  `.zero`) or start with `_`.
- **`every_extension_highlights_its_sample`, against the module** (ignored;
  `scripts/build-grammar-wasm.sh` and the Grammars workflow run it with the
  built modules): `load_dir` registers each module with its `indents.scm`
  through `register_language_reporting`, and a query the registration leaves
  out (it doesn't compile, or has a capture or predicate indent.rs refuses)
  fails that language, as the app would install it without indents.

## What it doesn't cover

- **Installed languages aren't updated.** The app never refreshes an installed
  grammar, so a Verse installed before its indents keeps none until it's
  removed and installed again. That's as for any other change to a published
  grammar.
- **Language pack tarballs** hold the artifact as the directory has it, the
  query and the key included (`scripts/package-language-pack.sh`), since the
  tarballs exist for this app's offline install. A released app that unpacks
  a tarball holding a language with `indents` refuses that language's
  manifest, and loads the rest; it can install the language online. Verse is
  in no pack, only in the tarball with every language.
- **The next file released apps refuse** (say a `folds.scm`) would need the
  same treatment, with its own suffix or folded into this entry. Past one,
  option 2 is the cleaner way: a schema 2 index beside the schema 1 one, once
  dropping schema 1 apps is acceptable.

## Tests

- `crates/fe-registry/tests/grammar_index.rs`:
  `an_indents_query_gets_an_entry_of_its_own_beside_the_language_as_before`
  (the language's entry and artifact are unchanged byte for byte, the packs
  too, the written index parses, every language entry has exactly the keys
  released apps' `Language` has, and the language's files are all names their
  `allowed_name` takes), `resolving_puts_each_indents_entry_in_its_languages_place`,
  `an_indents_query_that_cannot_be_published_is_refused` and
  `an_indents_entry_must_claim_nothing_beside_its_language`.
- `crates/fastedit/src/grammar_install_index_tests.rs`:
  `a_language_with_an_indents_entry_installs_its_indents_query` (offered once
  under its own key with the indents digest, installed with `indents.scm`,
  registered by the real loader, and `suggest_indent` uses it).
- `crates/fastedit/tests/language_pack_per_pack.rs`:
  `named_indents_query_is_packed_or_fails_the_script` (however the `indents`
  line is spaced, quoted or commented; one the script can't read fails it).
- `scripts/test-publish-grammar-registry.sh`, run by
  `crates/fe-registry/tests/publish_script.rs`: the fixture's ruby has an
  `indents.scm`, so `ruby.indents` is published as its own release with its
  files and ruby's source in its notes.
- `crates/fe-syntax/tests/wasm_parity.rs`:
  `an_indents_query_is_named_present_and_of_indent_captures` (the text check)
  and `the_module_check_fails_an_indents_query_that_does_not_load` (the module
  check's `load_dir`, on the JSON fixture module with part A's bad queries).
