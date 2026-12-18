---
task_uid: "01ma37z8epk4kss5snh7pbnx3a"
task: "T2565"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "tests::ssh_location::a_windows_path_is_a_posix_ssh_path passes: ssh_on(\"box\", C:\\Users\\me\\app) is ssh://box/C:/Users/me/app and a POSIX root is kept"
    required: true
    manual: false
  - id: "C2"
    text: "rg -n 'ssh://.*display\\(\\)' crates/fe-workbench/src lists only tests/remote_window.rs, tests/remote_open_shim.rs (T2351's scope), tests/remote_trust.rs (T2357's scope) and tests/git_askpass.rs (a git remote URL, not a location; out of scope per the spec)"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest -p fe-workbench tests::plugin_buffer_scope structural_search_tests tests::remote_lsp tests::remote_trust_not_local tests::remote_no_ai passes"
    required: true
    manual: false
---

# Remote tests build ssh:// locations through the Windows-safe tests::ssh helper, not by formatting a local path

## Problem

T2526 moved the Windows-safe ssh location helper to `crates/fe-workbench/src/tests/mod.rs:420` (`ssh(root)`:
the path part made POSIX, `/C:/Users/...` rather than `C:\Users\...`, which `ProjectLocation::parse`
rejects). Its implementation notes list tests that still build the URL by hand with
`format!("ssh://…{}", path.display())`, so on Windows they panic in setup before reaching their assertions.
The ones compiled on Windows:

- `crates/fe-workbench/src/tests/plugin_buffer_scope.rs:442`
- `crates/fe-workbench/src/structural_search_tests.rs:178`

and, Unix-only but the same pattern: `crates/fe-workbench/src/tests/remote_lsp.rs:116`.

## Change

- In `tests/mod.rs`, add `pub(crate) fn ssh_on(host: &str, root: &Path) -> ProjectLocation` holding the
  current body, and make `ssh(root)` call `ssh_on("neon", root)`.
- Switch every site above to `ssh` / `ssh_on`. remote_trust.rs (:85 Fixture::on, :109) has the same pattern but is in blocked T2357's scope; leave it, and note it in Implementation notes for a follow-up after T2357 lands.
- New `tests/ssh_location.rs` (listed in `tests/mod.rs`): `ssh_on("box", Path::new(r"C:\Users\me\app"))`
  is `ssh://box/C:/Users/me/app` and a POSIX root is kept as is; this runs on every platform.
- Out of scope: `tests/remote_window.rs:52` and `tests/remote_open_shim.rs` are `#![cfg(unix)]` and in
  T2351's (lent) scope; `fastedit/src/ipc_diff_tests.rs:177` converts correctly in its own crate;
  fe-git and `git_askpass.rs` build git remote URLs, not locations, and are Unix-only.

## Implementation notes

- Reused `tests::ssh` (tests/mod.rs); its body is now `ssh_on(host, root)`.
- Follow-up after T2357 lands: tests/remote_trust.rs:85 and :109 still format `ssh://<host>{path}` by hand; `tests::ssh_on` fits both.
- C2's pattern also matches tests/git_askpass.rs:154. It builds a git remote URL, not a location, and the spec puts it out of scope, so it is unchanged.
