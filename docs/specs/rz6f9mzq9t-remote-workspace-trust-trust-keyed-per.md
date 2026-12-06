---
task_uid: "01m916znagzb8bp2rz6f9mzq9t"
task: "T817"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A trusted `ssh://neon/home/me/src` covers its subfolders on neon only; it never covers the same path on another host or locally, and a remote folder never inherits from a local one (kiln/crates/kiln-core/tests/remote_trust.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "The first open of a remote folder asks \"Trust the folder app on neon?\" with the usual buttons; connecting trusts nothing; Trust Folder / Don't Trust Folder work in remote windows (crates/fe-workbench/src/tests/remote_trust.rs)"
    required: true
    manual: false
  - id: "C3"
    text: "Language server launch, runs, tasks, notebook kernels and plugin roots are gated with the window's location; a remote project's plugin directories are not loaded even when trusted, and the restricted-mode notice says \"Plugins from this project aren't loaded in remote windows.\""
    required: true
    manual: false
---

# Remote workspace trust: trust keyed per folder per host with per-host ancestors, the trust prompt naming the host, and a remote project's own plugins never loaded (remote 11) (Mac T2073)

# Remote trust (remote 11)

D § 9 (all of it), design § 8. Card 1f-keys already keyed the trust store by text; this card adds the per-host ancestor rule, the prompt and the plugin rule.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- **Per-host ancestors** (kiln-core `trust.rs`): a remote key's trust is
  the nearest decided of it and its ancestors on its own host
  (`uri_ancestors`: the URI cut back at each `/` of its path, down to
  `ssh://neon/`, scheme and host part kept as exact text). Local lookups
  never see remote keys and the reverse. `location_keys.rs`'s
  `a_remote_folder_has_only_its_own_decision` asserted the old rule; it
  is now `a_remote_folder_inherits_only_from_its_own_host`.
- **RootTrust by location** (kiln-shell `trust.rs`): the root, pending
  writes and the prompt's folder are `LocationKey`s.
  `RootTrust::resolve_location` takes the canonicaliser; `resolve` (local)
  is unchanged for its callers. New `decide_location`,
  `decided_location[_itself]`, `location_decisions`. `TrustPrompt::remote`
  gives a remote folder its own question and detail; `TrustPrompt::text`
  is public so the notebook's Trust Folder asks in the same words.
- **The window's location** (fe-workbench `trust.rs`): `TrustKeys` keys a
  path in a window as a folder on the window's machine (a remote window's
  as `ssh://host/<path>`); `Workbench::trust_keys()` gives it. The remote
  root is canonicalised on the host through `hosts.fs` off the main thread,
  so it resolves once the link answers. If the host can't say, the root
  stays unresolved, so untrusted and unasked, with a Trust Folder made
  meanwhile pending (review F3): `RootTrust::resolve_location`'s
  canonicaliser returns `Option`, and `RootTrust::retry` tries again.
  The window retries each time its host's `RemoteLink` turns Connected
  (`retry_trust_on_connect`, held by `RootTrust::retry_with`), and, since
  a retry asked for while an attempt is still under way does nothing
  (review round 2), kiln-shell tells it of every failure
  (`TrustHost::root_unresolved`), after which it retries with a backoff
  (`retry_delay`: 0.5 s doubling to 30 s) whenever the host is reachable
  then: a link that connected mid-attempt, or a failure while connected.
  The
  T2302 gates in `resolve_trust`/`set_root_trust` are gone; Trust Folder
  and Don't Trust Folder work unchanged in remote windows.
- **Gates**: tasks, runs, tests, builds, debug launches and LSP at the
  root go through `root_trusted()`, now the location's trust. LSP marker
  roots (`untrusted_root`, `set_lsp_trust`) and the notebook's folders
  (header, Trust Folder, `run`, `still_trusted`) ask through `TrustKeys`.
  No notebook kernel op (run, interrupt, restart) works in a remote
  window, trusted or not (review F1/F2): the kernel script is written
  locally, `TrustedFolder::check` canonicalises locally, and engines are
  keyed by path alone, so a remote window could reach a local window's
  kernel. `Hub::command` refuses with "Notebook kernels don't run in
  remote windows yet." until kernels start on the host. In a remote window no language server starts, trusted or
  not: the only launcher is fe-lsp's `LocalLauncher`, which would run the
  server on this machine in the host's path; phase 6's `RemoteLauncher`
  lifts this in `set_lsp_trust`.
- **Plugins**: `plugin_host::open_roots`/`trusted_roots` never give a
  remote window's root to plugins (open, untrusted to them). A remote
  project's own extensions already never load: fastedit's
  `settings_root` is `None` for a remote window, so
  `workspace_extensions::follow` gets no root. The remote prompt's
  detail says "Plugins from this project aren't loaded in remote
  windows." (`workbench-extensions-trust-remote-plugins`), and so does
  the restricted-mode notice (review F4): a warning toast in the window,
  with a Trust Folder action, whenever a remote root settles untrusted
  (Don't Trust, or a remembered decision). kiln-shell tells the host its
  root's decision as it settles through `TrustHost::root_decided`
  (default no-op).
- **Reused**: kiln-core `TrustStore`/`LocationKey`, kiln-shell `RootTrust`,
  `trust::location_key`, `Workbench::is_remote` (dock) for the plugin and
  LSP rules, `crate::local_hosts` for test windows.
- **Follow-ups**:
  - `tests/mod.rs`'s `trust_remote_roots_for_test` stand-in (used by
    `tests/remote_pty_window.rs`) is obsolete: remote windows now take
    `set_root_trust` on their host. `tests/mod.rs` was claimed by T805, so
    the stand-in stays (honoured by `Workbench::trust_keys`) and
    `tests/remote_trust.rs` is registered from `lib.rs` instead of
    `tests/mod.rs`. Drop both and move the registration.
  - Per-folder lookups by bare path still read this machine's trust for a
    host path in a remote window: `run_consent.rs` `load`
    (`decided`/`decided_itself` on `canonical(root)`, a local syscall),
    `lsp_format.rs:448` (formatter folders), `lsp_project_consent.rs:561`,
    `debug_consent.rs:2484`. They key consent records by local path too,
    which phase 6 (runs, formatters on the host) has to change anyway;
    they should take `Workbench::trust_keys()` then.
