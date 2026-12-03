---
task_uid: "01m7zmq131bq01c5s8s1ebhjdg"
task: "T742"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test tests::debug_consent::a_ruby_required_library_change_asks_again passes (cargo nextest run -p fe-workbench debug_consent): RUBYOPT=-r\u003cname\u003e and ruby -r \u003cname\u003e resolve over the parsed -I list (attached -I\u003ca\u003e:\u003cb\u003e included) with Ruby's .rb/.so/.bundle suffix rules, the resolved file enters the consent hash, changing it asks again, and an unresolvable name is flagged (review F16)"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::debug_consent::jvm_class_path_lists_are_anchored_and_hashed passes: -cp a:b, -classpath, --class-path=a:b, -Djava.class.path=a:b and dir/* wildcards go through one contextual path-list parser shared by anchoring, hashing and watching, so no entry is read from the project and changing one asks again (review F19)"
    required: true
    manual: false
---

# Debug consent: Ruby -r/-I names resolved by Ruby's lookup and JVM class-path lists anchored like hashing (T662 review F16, F19 follow-up) (Mac T1859 follow-up)

# Debug consent: runtime-resolved names and JVM class-path lists (T662 review F16, F19)

Follow-up from T662 (Mac T1859), whose C2 was narrowed (rev 7) to the invocation forms it covers. The user chose to narrow and file the rest (2026-11-21).

## Problem

`crates/fe-workbench/src/debug_consent.rs` hashes the files an adapter invocation names directly by path, through the preload lists (C6) and through the JVM option variables (C8). Two families of names still escape the consent hash or its anchoring:

- **F16 (high), Ruby:** `RUBYOPT=-r<name>` / `ruby -r <name>` names a library that Ruby resolves by its own lookup rules: the `-I` directories and `$LOAD_PATH`, then the `.rb` and `.so` (`.bundle` on macOS) suffixes. Attached `-I<a>:<b>` lists are not split. Changing the file Ruby actually loads doesn't ask again.
- **F19 (high), JVM:** `-cp a:b`, `--class-path=a:b`, `-classpath`, `-Djava.class.path=a:b` and `lib/*` wildcards are hashed but not anchored. Anchoring and hashing use different parsers, so a launch can read the project's own entries.

## What to build

- One contextual path-list parser for Ruby `-I` and JVM class paths, used alike by anchoring, hashing and watching (the C6 pattern).
- Resolve Ruby `-r` names the way Ruby does over the parsed `-I` list, and hash the file it would load. A name that doesn't resolve is flagged, not skipped.
- JVM class-path entries, including the `--class-path=` equals form and `dir/*` wildcards (every `.jar` in `dir`), enter the hash and are anchored to the extension.

Tests go in `crates/fe-workbench/src/tests/debug_consent.rs`, beside T662's.

## Implementation notes

Design calls and known limits are in
`docs/decisions/s8s1ebhjdg-debug-consent-runtime-names.md`.

Reused: `debug_consent.rs`'s `option_words`, `encode_word`, `file_hash`,
`without_wildcard`, `adapter_files`/`files_through` and the link tracking;
`lsp_consent::workspace_tree_hash` for class path folders outside the
extension. One T662 expectation changed: an attached `RUBYOPT=-r./x` is now
keyed `$RUBYOPT=-r <path>`, as every `-r` name is.

Review round 1 (9cdnp7): F2 fixed (a `~` whose home isn't known is
unverifiable). F1 disputed: C1 and "What to build" ask for lookup over the
parsed `-I` list with unresolved names flagged; Ruby's built-in and gem folders
are a known limit in the decision file, for a follow-up. F3 disputed: kiln
refuses to watch files outside an extension
(`kiln/crates/kiln/src/extensions.rs:1214`), outside this card's scope.

Review round 2 (0fyn9r): F1 fixed as the review offered, an unresolved `-r`
name is now unverifiable. F3 fixed: what's read outside the extension is watched
with the existing `kiln_core::watch::ConfigWatcher`. F4 disputed: it is T664,
already on main, which finish rebased this branch onto.

Review round 3 (9zghe0): F1 and F3 fixed. A native library found for a bare
`-r` name, and an adapter reading more outside its extension than is watched,
are unverifiable.
