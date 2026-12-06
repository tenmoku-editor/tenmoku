---
task_uid: "01m90nvs99a94608qesztyxse1"
task: "T806"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Replacing an installed plugin from a file with a different build of the same id leaves no grant record, and its next load prompts as a new plugin"
    required: true
    manual: false
  - id: "C2"
    text: "Replacing it with a byte-identical package keeps its grants"
    required: true
    manual: false
  - id: "C3"
    text: "The Replace prompt says the plugin will ask for its permissions again, and names a registry-verified plugin being replaced by one that is not; that replacement also removes the old plugin's secrets"
    required: true
    manual: false
---

# Replacing an installed plugin from a file keeps the old one's grants, secrets and data, and the toast says it will ask: forget the grants on Replace unless the package is identical (security review 2 P3) (Mac T2310)

Security review 2 (2026-12-01), finding P3. Low-medium (needs the user to install the attacker's archive and click Replace).

## The defect

Grants are kept per plugin id and nothing ties them to what was granted to: `evaluate` loads a plugin at once when its manifest asks for nothing the record doesn't cover (`kiln/crates/kiln-plugin/src/grants.rs:241-242`), and the SHA-256 computed at load (`crates/fe-workbench/src/plugin_host.rs:1431-1452`) only goes into its identity. Install from File over an installed id asks only "Replace … ?" (`crates/fe-workbench/src/extension_install.rs:1648-1669`) and places the new folder; the grant record, the keychain secrets (`ext.<id>.*`) and the data folder stay. The toast then says it asks before it runs (`extension_install.rs:1397-1400`), which is false here.

Attack: an archive that declares the id of a plugin the user already granted `process.spawn`, `net:` hosts or `fs.write` to (a registry-verified one included), asking for the same or fewer capabilities. Replacing runs it at once with those grants, that plugin's secrets and its data.

## The fix

- Replacing an installed plugin from a file forgets its grant record (`GrantStore::forget`, as Uninstall does at `plugin_manage.rs:474`) before the new one can load, so it prompts as a new plugin, unless the new package is byte-identical (same wasm SHA-256) to the one installed.
- The Replace prompt's detail says the plugin will ask for its permissions again, and names it when the installed one is registry-verified and the new one is not.
- Its secrets are removed with the grants when the replacement is not registry-verified and the installed one was (a different publisher by definition); otherwise they stay, since the user re-grants first. Data stays.
- A plugin folder removed by hand and put back is out of scope (the id is the only identity there is; note it in docs/plugins).

## Tests

New file `crates/fe-workbench/src/tests/extension_replace_grants.rs`, declared from `src/tests/mod.rs`: replacing a granted plugin with a different build of the same id leaves no grant record, and the plugin's next load is a `Prompt::NewPlugin`; replacing it with the identical package keeps the record.

## Implementation notes

- `Staged::replacement` compares the installed and new component's SHA-256. The grants are forgotten when they differ, when only one side has a component, or when either can't be read. It is read again after the prompt is answered.
- `plugin_manage::replace_plugin` reuses `hold_plugin`, `settled`, `release_plugin`, `GrantStore::forget` and `PluginSecrets::delete_all`. It removes the secrets, the grants or both before placing, and places nothing if that fails. The hold is released as `Restored` after success too, so the plugin is decided again even if the rescan arrived during the hold.
- Losing registry verification removes the secrets whether or not the component changed (review F1); the grants of an identical component stay.
- Not done, review F2 (follow-up): the replacement is read again after the prompt, but not under the hold, and a changed outcome isn't asked about again (`install_asking` in `extension_install.rs`).
- The success toast no longer says "It asks before it runs" for an identical replacement.
- `install_extension` (the library function, used by tests) and registry installs are unchanged: the spec covers replacing from a file.
- Carried T735 F3: a registry listing is dropped when the command is run again or any modal shows or is dismissed before it answers.
- Tests reuse `test_support_window::registry_window`, `tests::toasts` and kiln's `MemoryStore`. These are private to modules outside this scope and should move to shared test support: `until` (`plugin_manage_tests.rs:385`, `extension_replace_grants.rs:145`), command `dispatch` (`plugin_manage_tests.rs:413`, `extension_replace_grants.rs:274`), picking an install source (`extension_install_tests.rs:547`, `replace` in `extension_replace_grants.rs`), and writing a plugin folder (`plugin_manage_tests.rs:121`, `source` in `extension_replace_grants.rs`).
