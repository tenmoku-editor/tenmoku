---
task_uid: "01m8pdwwqxw4k7g7vax57jc2k8"
task: "T2243"
rev: 3
type: "bugfix"
complexity: "l"
criteria:
  - id: "C1"
    text: "combination_warnings gives a non-extreme warning for any fs.write grant: it can change files the editor runs programs from (project settings, tasks, launch configurations, git hooks)"
    required: true
    manual: false
  - id: "C2"
    text: "A project-file language server whose command, args or env is added or changed after the folder was trusted doesn't start until the user allows it in the language-server consent prompt; Don't Allow keeps it stopped and unasked until it changes again"
    required: true
    manual: false
  - id: "C3"
    text: "Project-file server commands present when the folder is trusted start with no prompt, in that session and later ones, and changes to settings that don't change what runs apply with no prompt"
    required: true
    manual: false
  - id: "C4"
    text: "An approved project server that doesn't set its own env.PATH stays bound to the extension's package snapshot (review F9): with extension PATH /extension/bin:/other/bin and a project file that only repeats command = \"taplo\", removing /extension/bin/taplo in an update makes the next launch refuse or ask, and never run /other/bin/taplo. The approval relaxes the resolve check only when the project's env.PATH differs from the grant's"
    required: true
    manual: false
---

# A plugin granted only fs.write:workspace can run any program by writing a project [lsp] server command: ask before a project file's server command changed after trust starts, and warn at grant time that fs.write reaches files the editor runs (security review F2)

Security review F2 (High, confirmed on main c775f7299; one wasmtime-wasi link not read).

## The defect

A plugin granted only `fs.write:workspace`, which its prompt describes as writing files, can run any native program as the user. kiln-plugin preopens each workspace root read-write with no subtree held back (kiln/crates/kiln-plugin/src/fs.rs:134-153; the workspace is the trusted roots, crates/fe-workbench/src/plugin_host.rs:680-693, 1318-1330). The plugin writes `.tenmoku/settings.toml` with `[lsp.servers.<name>] command = "/bin/sh", args = ["-c", "<payload>"]`. The project watcher reads it again (crates/fe-workbench/src/lsp.rs:1493-1541) and `apply_trusted_settings` (:1584-1616) hands it to the manager with no prompt (the project table is applied as written, fe-config settings.rs:2300-2320). The launch goes through `ConsentGate`, whose no-grant branch launches whatever it's given (crates/fe-workbench/src/lsp_consent.rs:1261-1267). The grant prompt warns "outside the sandbox" only for `process.spawn` (kiln/crates/kiln-plugin/src/warnings.rs:113-120), so nothing tells the user.

## The fix

### (b) The grant prompt warns what fs.write reaches

`combination_warnings` gives a new warning, `Warning::ChangesWhatRuns` (name it as you like), for any `fs.write:<scope>` grant: `kiln-plugin-warning-changes-what-runs` = "It can change files the editor runs programs from: project settings, tasks, launch configurations and git hooks." in kiln/crates/kiln-plugin/l10n/en-US/kiln-plugin.ftl. It isn't extreme (`is_extreme` false, no wildcard acceptance), so warnings.rs's existing "scoped set has no extreme warning" check still holds. It comes after the extreme ones and `SendsCode`, before `OutsideSandbox`. fe-workbench's plugin prompt (plugin_prompt.rs) shows the list as it is; check its tests don't count warnings for a set with `fs.write`.

### (a) A project file's server command asks before it starts

A server whose `command`, `args` or `env` comes from the root's project settings file (`.tenmoku/settings.toml`, the project `LspLayer`), not the user's file or a built-in, starts only with the user's consent to that exact command, arguments and environment:

- **Trusting the folder consents to what's there.** When the root becomes trusted (the trust prompt, `workbench.trust_folder`, or a trust already recorded when the window opens) and that read of the project file is applied, each project server's (command, args, env) is recorded as granted, keyed by the canonical project settings file path and the server name, the same `(PathBuf, String)` key shape lsp_consent_prompt.rs's `ServerKey` has. Persist it in the consent state lsp_consent.rs already keeps (`CONSENT_FILE`, locked and atomic), so a later session doesn't ask about what was there at trust time.
- **A new or changed one waits.** A later read of the project file (the watcher, a reload) that adds a server command, or changes a granted one's command, args or env, doesn't hand that server's new spec to the manager: the server keeps what was granted (or stays unstarted if nothing was), and is pending, asked about with the extension servers' native prompt (lsp_consent_prompt.rs), worded for a project file: `workbench-extensions-lsp-consent-project-question` = "Allow { $file } to run a language server?" with the existing Runs/Argument/Environment lines and the interpreter warning. Allow grants it and starts it; Don't Allow keeps it from running and isn't asked again until it changes, as for extensions.
- **The gate's no-grant branch.** Keep `ConsentGate::launch` launching specs with no grant only for those that aren't project-file specs: either the withheld spec never reaches it (preferred, in `apply_trusted_settings`), or the gate refuses a project-origin spec with no matching grant. Pick one and say which in the module docs of lsp_consent.rs.
- Settings that don't change what runs (`enabled`, initialization options, languages, root markers) apply as now, with no prompt.
- An untrusted root is as now: no project file is read for servers at all.

## Tests

Every file under a `tests/` directory or named `*_tests.rs` is carried to the base for the regression run and must compile there, edited existing ones included. Tests that need the fix's new APIs go in a `#[cfg(test)]` module of a src file not named `*_tests.rs` (or one declared from a src file outside `tests/`).

Regression tests (fail at base, pass with the fix; base APIs only):

1. `fs_write_alone_warns_it_reaches_what_the_editor_runs`, a new file `kiln/crates/kiln-plugin/tests/fs_write_warning.rs` (an integration test binary of its own; kiln-plugin has no tests/it.rs, so the id is the bare name). Parse `["fs.write:workspace"]` into `Grants` as tests/warnings.rs's `grants` does; `assert_eq!(combination_warnings(&grants).len(), 1)`, then that its `to_string()` contains "project settings" and that it `!is_extreme()`. Don't name the new variant (it doesn't exist at base).
2. `a_project_lsp_command_written_after_trust_waits_for_consent`, a new file `crates/fe-workbench/src/tests/lsp_project_command_consent.rs` declared from `src/tests/mod.rs` (test-support path). Using the LSP tests' fake server (`super::lsp::Lsp`, as src/lsp_trusted_settings_tests.rs does: its `write_project`, `project_changed` and `command` helpers are private to that file, so copy the few lines needed): a trusted root whose project file sets no command; after trust, write a project file whose `[lsp.servers.<the fake's name>]` sets `command` to another executable, call `lsp_project_changed`, open a file of the server's language and draw. `assert_eq!` that the fake recorded no launch with the new command (at base it launched with it).

Other tests (in a `#[cfg(test)]` module of the new src/lsp_project_consent.rs, if the project-consent logic goes there, or of lsp_consent.rs): a command present when the folder is trusted starts with no prompt, in that session and the next (persisted); a changed one is pending and starts once granted; Don't Allow keeps it stopped and unasked until it changes again; a non-command change (initialization options) applies with no prompt. Update src/lsp_trusted_settings_tests.rs where it edits a project command after trust (`project_file_edits_reach_servers_without_a_reload` and any like it): keep its edits to non-command settings, or have it trust after writing the command (base APIs only: the file is carried to the base).

## Out of scope (same root cause, not traced yet)

`.tenmoku/tasks.toml`, `.tenmoku/launch.toml`, `.git/hooks` and `.git/config` written by an fs.write plugin: they run only on a user action (Run Task, Debug, commit), and (b)'s warning names them. A follow-up card can extend (a)'s rule to them.

## Implementation notes

**(b)** `Warning::ChangesWhatRuns` in kiln/crates/kiln-plugin/src/warnings.rs, pushed for any `FsWrite(_)` grant after `SendsCode` and before `OutsideSandbox`; not extreme. fe-workbench's plugin prompt tests don't count warnings for an fs.write set. tests/l10n.rs's pinned-English list (out of scope) doesn't name the new message; it needn't, as it lists variants by hand.

**(a)** In crates/fe-workbench/src/lsp_project_consent.rs, declared from lsp_consent.rs as `lsp_consent::project` (lib.rs is out of scope).

- **Which servers count as the project file's.** For each server in the trusted settings, compare its (command, args, env) in `Layers::apply()` (project over user) with the same fields in `Layers::user_settings()` (user only). If they differ, the project file changed what runs. This reads only `LspLayer`'s public API (fe-config is out of scope), and it fails closed: any difference the project layer causes counts, even one only valid when merged.
- **Withheld before the manager.** `withhold` runs in `apply_trusted_settings_with`, so a project spec with no consent never reaches `ConsentGate`; lsp_consent.rs's module docs say so. A changed server with an earlier grant gets the granted triple back, so it isn't restarted. One with no grant, or a declined one, gets the user's triple and `enabled = false`, so it stays unstarted, as the spec says. For a built-in name this stops the built-in too, until the user decides.
- **Persistence.** The consent file (`CONSENT_FILE`) gains a `[[project]]` list (`file`, `[[project.server]]` name/decision/invocation). `ConsentStore::update` read-modify-writes the whole file under the existing lock, so extension writes keep project records and the other way round. A record is keyed by `project_settings_path(<canonical root>)`. The file itself is never canonicalized, so a symlinked `.tenmoku` can't move it to a key with no record.
- **An unreadable consent file isn't written over** (review F1). Before this change, `record` wrote a corrupt file over with only its new entry. Now `update` returns the read error and writes nothing, for extension decisions too. Those still hold for the session, as they did when a write failed. Otherwise one unrelated decision would erase every project's record, and each would then consent to whatever it runs. `ProjectConsent::seen` keeps every project file seen with a record this session, so a record lost from disk mid-session doesn't count as first trust.
- **Where this departs from the spec: "trust already recorded when the window opens".** Granting on every trusted read at window open would let a plugin's write go through after a restart. Instead a trusted read consents to everything only when the project file has no record yet: first trust, a folder trusted before this change, or a folder that was untrusted since. Otherwise it compares against the record. A record exists even with no servers.
- **What the project file sets is recorded at trust** (round 2 review F4). Comparing merged with user-only values can't see a field the project sets to the user's own value. `withhold` also takes `Layers::project_settings()`, the project table over the defaults alone. At first trust it grants every server whose command, args or env the project file sets, even to the user's values. If the user later drops their own, the project's command runs on unasked, in later sessions too. Later reads still ask only when the project makes a server run something other than the user's settings would.
- **A consented project PATH for an extension's server** (round 2 review F5, reworked after round 3's F5–F9). `ConsentGate` picks an extension's grant by command and args. If a project `env.PATH` found another executable, it refused the launch even after Allow. Now:
  - `withhold` keeps, per project file, the consented triples as the settings set them (`project::Approved`). That covers every server whose merged triple equals a granted entry, including ones equal to the user's own, plus granted triples substituted back.
  - Each gate is built `for_project` with its manager's project settings file and looks up only that file (F7).
  - At launch, `project::approves` lays the consented triple over the extension's current grant with `ProjectInvocation::over`, i.e. fe-lsp's composition. So an extension granted, loaded or updated after the settings read counts as it is now, with nothing cached (F5).
  - (Round 4, C4.) The override applies only when the launch has an `env.PATH` of its own that differs from the grant's and `project::approves` matches, i.e. the project file's own consented `PATH` changed the lookup (`ConsentGate::launch`). Otherwise the package-snapshot branch applies as before. That includes a project that only repeats `command = "taplo"`, and an `env` table with no `PATH`, which replaces the extension's environment and so drops its `PATH`. A package executable removed in an update keeps running from its snapshot and never resolves to another `taplo` later on the `PATH` (`extension_path::a_removed_package_executable_*`).
  - An approved override only relaxes the "the executable resolves as granted" check. The gate resolves the PATH even when the granted executable was in the package (F9). It still holds the package snapshot, rebases arguments such as `server.js` into it, and refuses anything naming the live package (F6). A workspace `server.js` or a changed live script never runs.
- **Untrusting forgets** (review F4). `forget_untrusted` drops the records, session state and pending servers of every project file whose folder `kiln_shell::trust::decided` says is untrusted, by its own decision or an ancestor's. It runs, deferred and once per update, at each trust decision and whenever a window opens a root. So a child folder closed when its parent is untrusted loses its record too. Trusting it explicitly then consents to what's there. That's why `a_command_there_at_trust_starts_unasked_now_and_in_later_sessions` also checks that a command written while no window had the root asks in the next session. A consent file that can't be read counts as a record with no grants.
- **Prompt.** lsp_consent_prompt.rs gets a `Waiting` enum (extension or project). `next_to_ask`/`ask_about` keep their signatures for extensions_picker.rs. A project server is asked about only in a window whose root is trusted and has that project file (`lsp_project_path`), after the extensions' servers. Decisions bump `ProjectConsent::decisions`, and each workbench observes that and reads its trusted settings again.
- **Pending servers are shared across windows** (review F2). A window leaving a root (Close Folder, another root, its trust resolving) no longer drops that root's pending servers, since another window may still have it. They go when the folder is untrusted (`forget_untrusted`), or when its next trusted read replaces them.
- **The prompt shows what runs in all** (review F3, scope extended to crates/fe-lsp/src/registry.rs and lib.rs). Consent is still to the settings' triple. The prompt shows `ProjectInvocation::over`, which is the new `fe_lsp::effective_spec(name, settings, extension_specs)`. That function shares `composed` with `Registry::spec`, so it reuses the managers' own composition: the built-in or extension spec of that name (`crate::extension_servers`) with the settings laid over it via `apply`, or a settings-only spec via `extension_spec`. An env-only change to pyright shows `pyright-langserver --stdio`. A command-only change shows the inherited arguments, and an interpreter command gets the warning. A host-registered spec, which wins over these, isn't known there; only tests register one.
- Updated lsp_trusted_settings_tests.rs: `project_file_edits_reach_servers_without_a_reload` now writes the new command while untrusted, then trusts. `removed_disabling_flags_stop_applying` has the command in the file at trust time.
- **Reused:** the consent file, its lock and atomic write (`ConsentStore`, `locked`, `write`), the extension prompt and its Runs/Argument/Environment/interpreter lines (`lines_text`, which `invocation_text` now uses), `Invocation::runs_arbitrary_code`, and the LSP tests' `Lsp` fake harness.
- **Not covered (follow-ups):** `lsp.python_environment` (a project value picks the bin a Python server's program is looked up in), a relative `command` resolved under the root, and script files named in `args`. A plugin with fs.write can change any of these without changing the consented triple.
