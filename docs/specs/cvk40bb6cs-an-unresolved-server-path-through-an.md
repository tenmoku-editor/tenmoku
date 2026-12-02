---
task_uid: "01m8qb9p4cb553fwcvk40bb6cs"
task: "T788"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "An unresolved path through an absolute alias of the package, as an argument or a flag value (alias/missing/../server.sh, alias/future-file), launches from the consented snapshot or is refused, never the live package, even after the missing component appears"
    required: true
    manual: false
  - id: "C2"
    text: "The consent prompt doesn't list the recorded alias marker as a file"
    required: true
    manual: false
---

# An unresolved server path through an absolute alias of the extension package (alias/missing/../server.sh) isn't bound to the snapshot, so it can reach the live package once 'missing' appears (review F5 of T717) (follow-up of Mac T2032)

## Problem

Review kv3f2w of T717 (Mac T2032), round 5, finding F5 (high), carried as a follow-up after the user chose to dispute it as pre-existing on main: an unresolved server path through an absolute alias of the package can still reach the live directory.

If `alias` is a symlink (or other absolute spelling) that points to the extension package, then `alias/missing/../server.sh` isn't recorded while `missing` is absent. `name_in_package(live, name, true)` canonicalizes the alias, which fails for a missing component, so nothing is recorded at evaluation. At launch, the name can't be stripped against `grant.dir`, and `unbound` doesn't recognise the alias, so the argument passes through unchanged. If `missing` is later created in the live package, the unchanged argument or flag value resolves to the live server, not the consented snapshot. The same holds for `alias/future-file` and for the flag-value form (`--cfg=alias/missing/../server.sh`).

Instances: `crates/fe-workbench/src/lsp_consent.rs` around the `read_from` / `name_in_package` paths that T717 leaves (review lines 1552 and 1573 at T717's candidate 1f6b6e8).

## Fix

At evaluation (`read_from`), record an alias name that doesn't resolve: a marker carrying its in-package spelling, so rebase binds it into the snapshot (or the launch is refused) without consulting the live directory. The consent prompt must not list the marker as a separate file. Keep T717's flag-vs-value split and its package-root spellings as they are.

## Tests

Regression test, a new submodule of the existing `lsp_consent_tests` module: `crates/fe-workbench/src/lsp_consent_tests/alias_unresolved.rs`, declared by `mod alias_unresolved;` in `src/lsp_consent_tests.rs`, against base APIs only (`#[cfg(unix)]`, it needs a symlink). It grants a package, passes `alias/missing/../server.sh` (alias = an absolute symlink to the package) as an argument and as a flag value, creates `missing/` in the live package after consent, launches, and asserts the launched path is the snapshot's (`assert_from_snapshot`). Cover `alias/future-file` as well.
