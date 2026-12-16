---
task_uid: "01m9znam4xy16tnfx7wevmzb3q"
task: "T2526"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T2302

Findings of the review of T2302 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/tests/remote_trust_not_local.rs:19: The new regression test panics during setup on Windows. Interpolating a canonical Windows path produces text such as ssh://neonC:\Users\..., which ProjectLocation::parse rejects because it requires a slash-delimited absolute POSIX path. Consequently, the test never reaches its security assertions on that supported platform.
  fix: Extract and reuse the Windows-aware ssh path helper currently at crates/fe-workbench/src/tests/remote_no_ai.rs:71 through shared test support. Preserve the original local root for the trust decision and launch.
  instances: crates/fe-workbench/src/tests/remote_trust_not_local.rs:19

## Implementation notes

- F1: moved the Windows-aware `ssh(root)` helper from `tests/remote_no_ai.rs`
  to the shared test support in `tests/mod.rs`; `remote_trust_not_local.rs`
  uses it for both the location and the expected trust key. The launch root and
  the local trust decision keep the original local path. Checked on macOS only.
- Same `format!("ssh://…{}", path.display())` pattern, outside this scope, a
  possible follow-up: `tests/remote_open_shim.rs:324,553,586`,
  `tests/remote_window.rs:52`, `tests/remote_trust.rs:85,109`,
  `tests/plugin_buffer_scope.rs:442`. `tests/remote_lsp.rs:116` is Unix only.
