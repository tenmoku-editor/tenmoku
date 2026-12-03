---
task_uid: "01m7fms4feqa5xq233yesdawdk"
task: "T662"
rev: 7
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test tests::debug_consent::an_ungranted_adapter_never_launches passes (cargo nextest run -p fe-workbench debug_consent)"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::debug_consent::a_changed_invocation_asks_again passes (resolved executable, arguments, environment and the content hash of any extension file they name by path, through the preload lists of C6 or through the JVM option variables of C8), with interpreters flagged; and tests::debug_consent::a_replacement_grant_refuses_the_old_invocation passes: every launch is validated against the actual resolved invocation of the current contribution (executable, arguments, environment, named-file hashes), never only the grant's stored spec or the supplied arguments, and explicit user overrides are kept separate (review F6). Known limit: names a runtime resolves by its own lookup (Ruby -r library names with -I lists and .rb/.so suffixes) and JVM class-path lists (-cp, --class-path=, -Djava.class.path, dir/*) are not yet resolved or anchored; follow-up T742 (review F16, F19)"
    required: true
    manual: false
  - id: "C3"
    text: "Test tests::debug_consent::a_workspace_extension_contributes_only_after_trust passes; and tests::debug_consent::a_withdrawal_discards_an_in_flight_evaluation passes: an evaluation started before a withdrawal, untrust or extension removal and released after it (kiln's reload still pending) restores no adapter and keeps no grant active (review F10, F4)"
    required: true
    manual: false
  - id: "C4"
    text: "docs/decisions/vmtnmkay62-extensions-and-plugins.md §8 records debug adapters as a stage-1 kind, citing the debugger record's §13 Q1"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench --test l10n passes (ui_text_is_in_the_catalogue, keys_used_here_exist), with this card's strings in crates/fe-workbench/l10n/en-US/debug.ftl"
    required: true
    manual: false
  - id: "C6"
    text: "Test tests::debug_consent::preload_lists_hash_the_same_from_any_directory passes: one environment-variable-aware parser (mixed space and colon separators in LD_PRELOAD and DYLD_INSERT_LIBRARIES) serves anchoring, hashing and watching alike, with no any-existing-entry shortcut, checked by launching from another directory (review F3)"
    required: true
    manual: false
  - id: "C7"
    text: "Test tests::debug_consent::a_retargeted_directory_alias_asks_again passes: every directory-symlink mapping along a listed extension path and its target enter the consent hash even when traversal is deduplicated (both targets already reachable), cycle detection kept, and retargeting an alias asks again from the watcher alone, with no query or launch in between (review F9). For that, kiln's ExtensionSource::fingerprint (kiln/crates/kiln/src/extensions.rs) records each directory symlink along every listed extension path together with its target, so retargeting one, even between empty folders or folders whose files resolve to the same canonical files, changes the fingerprint and reaches on_extensions; tests in kiln/crates/kiln/tests/extensions_fingerprint_symlinks.rs (cargo nextest run -p kiln --test extensions_fingerprint_symlinks) cover a retarget between empty folders and between same-content folders. Known limit: a link chain reached through an entry that resolves to a regular file (e.g. mods/m.py -\u003e ../current/m.py) is hashed by the file's contents only, not its chain; follow-up T743 (review F9 remainder, with F18)"
    required: true
    manual: false
  - id: "C8"
    text: "Test tests::debug_consent::a_vertical_tab_separates_jvm_options passes: JAVA_TOOL_OPTIONS, JDK_JAVA_OPTIONS and _JAVA_OPTIONS split on exactly the JVM's whitespace set (vertical tab included, unlike Rust's is_ascii_whitespace), so a file named by an option after a vertical tab enters the invocation hash and changing it asks again (review F15, part of C2)"
    required: true
    manual: false
---

# Extension-contributed debug adapters: [contributes.debug_adapters] with the lsp kind's consent rules (debugger D15) (Mac T1859)

# Extension-contributed debug adapters: [contributes.debug_adapters] with the lsp kind's consent rules (debugger D15)

Source: `docs/decisions/r1b9dw3g0g-debugger.md` (the debugger record, approved with amendments 2026-11-13; §13 wins over §§1-12). Size **m**.

## Problem

Q1 (§13): extensions may contribute debug adapters under `lsp`'s consent rules. D14's
install flow writes its adapters as such extensions.

## What to build (§3 "Extension-contributed adapters"; §11 D15)

`[contributes.debug_adapters.<name>]` (`command`, `args`, `env`, `transport`,
`languages`, `types`), parsed beside `contributes.lsp` (`crates/fastedit/src/config.rs`),
gated exactly as `lsp_consent.rs` gates servers, with tests copied from
`crates/fe-lsp/src/extension_servers_tests.rs`. Keep `lsp_consent.rs` as is and write
`debug_consent.rs` beside it, unless generalising is smaller (record why).

## Not in this card

Installing (D14).

## Conventions for every debugger card (§13)

- **Strings.** Every user-visible string goes through the catalogue
  (`docs/decisions/xte5e7hqsw-i18n-design.md` §§ 4-5): `tr!` / `text!`, whole
  messages, plural selectors for counts. Workbench keys are `workbench-debug-…` in
  `crates/fe-workbench/l10n/en-US/debug.ftl` (the first card that needs the file
  adds it to `resources!` in `src/l10n.rs`); fe-dap's are in
  `crates/fe-dap/l10n/en-US/debug.ftl`; fe-gpui's in `crates/fe-gpui/l10n/en-US/debug.ftl`.
  A new command's title is the key `command-<id>` in the same file. Tooltips and
  accessible names count. Tests build expected text through the catalogue.
- **Accessibility.** Every control this card adds has an accessible name (an
  icon-only button names itself), and session changes are announced through
  `kiln_ui::a11y::announce` ("Stopped at line N", "Running", "Session ended").
- **Tests.** New tests go in new files, following today's placement:
  `src/tests/<name>.rs` declared from `src/tests/mod.rs` (ids `tests::<name>::<test>`),
  or an integration test under `tests/` for public API (ids bare, no binary prefix).
- **Design calls** go in your decision file `docs/decisions/<lane>-*.md` (exempt
  from scope). Where §13 and §§1-12 of the record disagree, §13 wins.

Platform: **Linux-OK** (headless tests only; no screenshot goldens move).

## Implementation notes

Design calls, including why `debug_consent.rs` doesn't generalise
`lsp_consent.rs`, are in `docs/decisions/33yesdawdk-debug-adapter-consent.md`.

**Ruling, 2026-12-02 (user).** This card gates adapters by `lsp_consent.rs`'s
consent rules, the whole-package grant of T1978 included, without T2024's
package snapshots: those are T799. F16 and F19 are T742; F9's remainder and F18
are T743. Asking the user about an adapter (F21) is T800, filed by the lead on
2026-12-03 under the same ruling: it extends `lsp_consent_prompt.rs`'s queue.
Until it lands no adapter an extension contributes can be allowed, so none
starts.

**Reused.** `lsp_consent.rs`'s `Invocation` (package hash, named-file hashes,
interpreter flag), `Decision` and `PACKAGE_INCOMPLETE`; `fe_lsp::LoginPath`;
`kiln_core::platform`'s `write_atomic`, `create_private_dir`, `private` and
`open_for_reading`; config.rs's `package_entries`; `tests::Disk`. Extended:
kiln's extension `Entry` (its link chain), fe-dap's `Registry` (consent check).

**To share, outside this card's scope** ("keep `lsp_consent.rs` as is"):

- The locked, per-key consent file: `ConsentStore` and `locked` in
  `crates/fe-workbench/src/debug_consent.rs:1178,1237` and
  `crates/fe-workbench/src/lsp_consent.rs:784,979`. The latter also keeps its
  own `write`, `create_dir` and `private` (`:999-1041`), which
  `kiln_core::platform` has.
- The evaluate, decide, apply and wake flow of a consent global:
  `debug_consent.rs:1685-1893` and `lsp_consent.rs:1247-1512,1688`.
- Hashing a file: `debug_consent.rs:922` (non-blocking, regular files only) and
  `lsp_consent.rs:631`, which should read as it does (T743).
- Following a link chain hop by hop: `kiln::extensions::symlinks_along`, which
  lists each mapping, and `lsp_consent_snapshot.rs:850` `resolve`, which gives
  where it ends (T799).
- A test's executable script: `tests/debug_consent.rs:47`,
  `lsp_consent_tests.rs:464`, `tests/test_runner.rs:140`,
  `tests/test_run_view.rs:333`.
