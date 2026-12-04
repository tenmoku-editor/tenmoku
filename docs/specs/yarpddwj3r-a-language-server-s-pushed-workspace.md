---
task_uid: "01m8xy28ww9kty6dyarpddwj3r"
task: "T449"
rev: 4
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "An edit the user didn't ask for (by_user == false) that contains any resource operation (create, rename, delete) and a text edit to a file that isn't an open buffer is refused whole, before any operation runs. A pushed edit with no resource operations checks each closed target by canonicalizing its nearest existing ancestor against the project roots, and is refused whole, changing nothing and with the outside-the-project message, if any falls outside. No overlay or filesystem simulation of earlier operations: the simulation code is deleted. Tests: one launch-free unit test for the mixed resource-operation refusal and one for the outside-root closed target; the rename-chain tests are dropped."
    required: true
    manual: false
  - id: "C2"
    text: "A rename or picked code action requested by the user still edits closed files outside the root, and open buffers are edited as before; the existing regression test still passes"
    required: true
    manual: false
---

# A language server's pushed workspace edit rewrites closed files anywhere on disk with no prompt: refuse a pushed text edit to a closed file outside the root, as file operations are (security review 2 L1) (Mac T2305)

Security review 2 (2026-12-01), finding L1. Medium-low today; it becomes the write half of a sandbox escape when plugins can supply workspace edits (T1711) and for remote language servers (T2069).

## The defect

A workspace edit's file operations (create, rename, delete) are refused outside the project's canonical root (`crates/fe-workbench/src/workspace_edit.rs:332-348`, `workbench-workbench-edit-outside`). Its text edits to closed files are not: `EditTarget::Closed` resolves the path (`lsp::resolve`, `crates/fe-workbench/src/lsp.rs:3244-3253`), checks it isn't open or named twice, reads it and writes it back (`workspace_edit.rs:686-706`) wherever it is. A server-pushed `workspace/applyEdit` reaches this with no user action and no preview (`crates/fe-workbench/src/lsp.rs:2328-2345`).

Attack: a language server (a project's consented one, or one steered by repository content) pushes an applyEdit that rewrites `~/.zshrc`, `~/.config/tenmoku/settings.toml` or `~/.ssh/config`. The file only has to exist, be closed and decode cleanly.

## The fix

In `apply_text_edits`' check of a closed target: when the edit isn't the user's (`by_user == false`: `workspace/applyEdit`, code actions on save, formatting), a closed file whose resolved path is outside the window's canonical root is refused with the existing `workbench-workbench-edit-outside` message, the whole edit changing nothing, as for file operations. An edit the user asked for (a rename, a picked code action: `apply_user_file_edits`) keeps reaching closed files outside the root, since a rename legitimately spans a sibling crate or a path dependency. Open buffers are unchanged (the user sees them change and can undo).

Note for the lead: if a picked code action's edit arrives as an applyEdit from its command, it counts as pushed and is refused outside the root. Say so in the decision file if that breaks a real server.

## Tests

Regression test, new file `crates/fe-workbench/src/tests/workspace_edit_outside_root.rs` declared from `src/tests/mod.rs`, base APIs only: `a_pushed_edit_to_a_closed_file_outside_the_root_is_refused`. A window on a temp root; a second temp folder holding `out.txt` ("a\n"); `workbench.apply_file_edits(vec![…Closed edit replacing "a" with "b" in out.txt…], cx)` (build the `FileEdits` as `refactor_preview_tests.rs` does). `assert!(result.is_err())` first, then that `out.txt` still reads "a\n". Second test, not regression: the same edit through `apply_user_file_edits` applies.


## USER decision (2026-12-02)

Refuse: a pushed workspace edit to a file outside the project roots is refused, not asked (the proposed answer).

## Implementation notes

- A pushed edit (`by_user == false`) is judged in `refused_edit` (`workspace_edit.rs`) before any operation runs: with a create, rename or delete in it, any text edit to a file that isn't an open buffer (a closed target, or a `Depends` branch with one) is refused whole; without one, each closed target's nearest existing ancestor, canonicalized, must be under the window's canonical root. No simulation of earlier operations. `Depends` branches are walked once per shared node. Each closed run is checked again as it applies (`outside_root`).
- Refusals use the existing `workbench-workbench-edit-outside` message, naming the file; for the mixed case it names the closed file the operations made unsafe to judge.
- A rename or picked code action (`apply_user_file_edits`) is unchanged, and `project_panel_ops.rs` routes the project tree's renames and moves through it. If a picked code action's edit arrives as an applyEdit from its command, it counts as pushed.
- Existing operation tests in `workspace_edit_ops_tests.rs` that mix operations with closed edits now apply as the user's (`apply_changes`), as a pushed one is refused.
- Reused: `FileEdits::closed`, `fe_lsp` test-support constructors `FileEdits::entry` / `OperationId::fresh`, the existing refusal message and `canonical_root`.
