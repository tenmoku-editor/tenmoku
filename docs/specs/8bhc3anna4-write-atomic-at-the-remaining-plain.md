---
task_uid: "01m8z6dcb8ne20m48bhc3anna4"
task: "T455"
rev: 2
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "`cargo nextest run -p fe-chat -p fe-runlog -p kiln-plugin -p kiln` and the existing lsp_consent and debug_breakpoints tests in fe-workbench pass unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "Each of the six files calls `kiln_core::platform::write_atomic`: `rg -n 'create_new\\(true\\)|fs::rename\\(\u0026(tmp|temp|temporary)' crates/fe-chat/src/store.rs crates/fe-runlog/src/history.rs kiln/crates/kiln-plugin/src/secrets.rs kiln/crates/kiln/src/model/persist.rs crates/fe-workbench/src/lsp_consent.rs crates/fe-workbench/src/debug_breakpoints.rs` finds nothing"
    required: true
    manual: false
  - id: "C3"
    text: "kiln/crates/kiln-core/tests/write_atomic.rs is untouched (AW1 owns it); a regression for the persist.rs fixed-name temp is `kiln/crates/kiln/tests/persist_unique_temp.rs::two_saves_at_once_do_not_share_a_temp` (add it)"
    required: true
    manual: false
---

# write_atomic at the remaining plain sites: fe-chat store, fe-runlog history, kiln-plugin secrets, kiln persist, fe-workbench lsp_consent and debug_breakpoints (reuse audit 5) (Mac T2162)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 5; the user approved acting on it. Every file:line below was re-checked on `main`.

# write_atomic at the remaining plain sites

`kiln_core::platform::write_atomic` (previous card) replaces the hand-written temp-write-rename at the sites that match its shape exactly (bytes, `sync_all`, rename, optional private mode, optional `sync_dir`):
- `crates/fe-chat/src/store.rs:163-178` (private mode, create+truncate temp; error wraps the temp path: keep the `StoreError::Io { path, error }` mapping at the call)
- `crates/fe-runlog/src/history.rs:187-203`
- `kiln/crates/kiln-plugin/src/secrets.rs:229-241` (`sync_dir` after the rename: the `sync_dir` option)
- `kiln/crates/kiln/src/model/persist.rs:147-156` (a fixed `.tmp` name with `File::create`; the unique name is a fix, say so)
- `crates/fe-workbench/src/lsp_consent.rs:600-616` (private)
- `crates/fe-workbench/src/debug_breakpoints.rs:567-580`
fe-chat and fe-runlog gain `kiln-core.workspace = true` (the normal direction: kiln-core depends on no fe-* crate).
Left alone on purpose: `fe-workbench/src/grammar_prompt.rs:1054` and `lsp_consent_snapshot.rs` (T2115 / T2032 hold them), `notebook_kernel.rs`, `extension_install.rs`, `agent_audit.rs` (not temp-write-rename), and the sites AW1 lists. `fe-buffer/src/local_history.rs` is a candidate but would add a kiln-core dependency to fe-buffer, which has none: do not.

## Reuse
Uses `write_atomic`; adds no helper.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

- Reused `kiln_core::platform::write_atomic` / `WriteOptions` at all six sites; no helper added.
- persist.rs: the fixed `<file>.tmp` is now a unique temp name (a fix).
- secrets.rs calls its own `sync_dir` after `write_atomic` rather than `WriteOptions::sync_dir`: its unchanged unit test injects the sync failure through that local seam.
- Removed the stale `l10n-allow.toml` literals for the old temp-name formats (fe-chat, kiln-plugin, fe-workbench); Cargo.lock gains `kiln-core` for fe-chat and fe-runlog.
- `lsp_consent.rs` has no site left: T801 moved the consent store out of it, so nothing there is migrated.
