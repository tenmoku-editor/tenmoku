---
task_uid: "01m8te789t1d2bje73wn8xycs7"
task: "T2302"
rev: 4
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "A window on a remote location is untrusted whatever this machine's trust file says about the same path or its ancestors, and shows no trust prompt"
    required: true
    manual: false
  - id: "C2"
    text: "Trust This Folder does nothing in a remote window, and a local window on the same path is trusted as before"
    required: true
    manual: false
---

# A remote window takes this machine's trust for the same path text, so a host's folder is trusted with no prompt: a remote location is never trusted until per-host trust lands (security review 2 R1)

Security review 2 (2026-12-01), finding R1. High once remote windows open (T2055 is active); not reachable in a release today because every production entry refuses a remote location (`crates/fe-host/src/location.rs:255-259`, `crates/fastedit/src/ipc.rs:972-980`, `reopen.rs:78-85`, `recent_picker.rs:211-218`).

## The defect

A window on a remote location resolves its trust as if its path were a folder on this machine. `Workbench::with_location` calls `workbench.resolve_trust(workbench.root.clone(), as_folder, window, cx)` (`crates/fe-workbench/src/workbench.rs:990`) with the path alone. `RootTrust::resolve` canonicalizes that path on the local disk (`kiln/crates/kiln-shell/src/trust.rs:334`) and `TrustStore::trust_of` answers with the nearest decided local ancestor (`kiln/crates/kiln-core/src/trust.rs:123`). The location-aware key exists but is dead code (`crates/fe-workbench/src/trust.rs:33-41`, `expect(dead_code, reason = "remote windows (remote 5) key their state by it")`).

Attack: the user has trusted `/Users/me/code` (or any ancestor) on this Mac. A window on `ssh://hostile/Users/me/code/x` is then trusted with no prompt, so that host's project `[lsp]` commands, tasks, launch files and workspace extensions get everything trust unlocks. T2073 (remote 11) makes trust per host, but it depends on T2055, so T2055 would land first with this open.

## The fix

Until T2073 lands, a window whose location is not `ProjectLocation::Local` is never trusted and never asks: `with_location` does not resolve trust from the path for a remote location, `root_trusted()` stays false, `set_root_trust` does nothing there, and no trust prompt shows. Local windows are unchanged. T2073 then replaces this with the per-host key. Leave a comment naming T2073 at the gate.

## Tests

Regression test, new file `crates/fe-workbench/src/tests/remote_trust_not_local.rs` declared from `src/tests/mod.rs`, base APIs only: `a_remote_window_is_not_trusted_by_a_local_folders_decision`. Build the window as `src/tests/remote_no_ai.rs`'s `opened(cx, true)` does (a temp folder, `ProjectLocation::parse("ssh://neon<root>")`, `Workbench::with_location` over `crate::local_hosts()`), but first record the local folder as trusted with `crate::trust::decide(&root, true, cx)`. After `cx.run_until_parked()` and a draw, `assert!(!workbench.read_with(cx, |w, _| w.root_trusted()))`. A second, non-regression test: the same folder opened as `ProjectLocation::Local` is trusted.

## Out of scope

Per-host trust, the prompt naming the host, plugins in remote projects: all T2073.


## Respec r2 (lead): T2063's remote pty tests

Three T2063 tests in `crates/fe-workbench/src/tests/remote_pty_window.rs`
(the program task, shell task and terminal on the host) call
`set_root_trust(true)` on a remote window, at line 106, so they can run tasks
(D §9). This fix makes that a no-op, so they fail. Don't `#[ignore]` them. Add a
test-only seam in `trust.rs` instead: a `#[cfg(test)] pub(crate)` method that
marks this window's remote root trusted, standing in for per-host trust until
T2073 lands. Its doc comment names T2073, and T2073 replaces it. Those three
tests use it in place of `set_root_trust(true)`. The seam must not exist outside
`cfg(test)`: in production a remote root stays untrusted, and Trust This Folder
still does nothing there. Both your regression tests and the three T2063 tests
pass.

## Respec r4 (lead): where the seam lives

The r2 seam broke the regression stage: it overlays every `**/tests/**` file onto
the base tree, and `remote_pty_window.rs` calling a `trust.rs` method that base
lacks fails to compile there (E0599, needs_human:infra). Replace the r2 seam's
shape (its rules still hold: test-only, names T2073, nothing `#[ignore]`d):

- The switch lives in `crates/fe-workbench/src/tests/mod.rs` (a test support
  path, carried to base): a thread-local flag plus
  `pub(crate) fn trust_remote_roots_for_test()` that sets it and
  `pub(crate) fn remote_roots_trusted_for_test() -> bool` that reads it, written
  against nothing but std, with a doc comment naming T2073 as its replacement.
- The three T2063 tests in `remote_pty_window.rs` call
  `trust_remote_roots_for_test()` before opening the window and keep their
  `set_root_trust(true)` call, so the file compiles and passes at base too.
- The fix reads the switch only under `#[cfg(test)]` (in `trust.rs` or
  `workbench.rs`, wherever a remote window resolves its trust): with it set, the
  remote root is trusted; without it, and always outside `cfg(test)`, a remote
  root stays untrusted and Trust This Folder does nothing there. Remove
  `Workbench::trust_remote_root_for_test` and its `cfg(test)` field.
- The regression tests in `remote_trust_not_local.rs` never set the switch.

Before rerunning finish, check the base side by hand: check out the base
versions of `workbench.rs` and `trust.rs` in a scratch copy, keep the `tests/**`
files, and run `cargo test -p fe-workbench --no-run`.
