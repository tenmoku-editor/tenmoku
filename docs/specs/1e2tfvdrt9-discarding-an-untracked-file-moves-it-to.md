---
task_uid: "01ma5mtabvgjdvvb1e2tfvdrt9"
task: "T2590"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests in git_stage_trash_tests pass: an untracked file discarded goes to the Trash, a mix restores tracked files and trashes untracked ones, and the prompt says Move to Trash"
    required: true
    manual: false
  - id: "C2"
    text: "a failed Trash reports an error and leaves the file; remote windows keep today's delete"
    required: true
    manual: false
---

# Discarding an untracked file moves it to the Trash instead of deleting it, with the prompt saying so (Changes 3/3)

## Problem

USER-reported 12-18 (Changes panel improvements, 3 of 3). Discarding an untracked file deletes it
permanently. crates/fe-workbench/src/git_stage.rs `classify` (~1182) marks an untracked path
`Discard::Delete`, and fe-git's `Repo::discard` (crates/fe-git/src/stage.rs ~125-154) removes it
with `remove_file` / `remove_dir_all`. The prompt warns that it's irreversible
(git_stage.rs ~693-704).

## Change

- Move discarded untracked files and folders to the system Trash instead. Use fe-project's existing
  `fs_ops::trash` (crates/fe-project/src/fs_ops.rs ~420), which the project tree's Delete already
  uses, and don't write another. Tracked files still go through `repo.discard`.
- Update the confirmation wording to match: "Move a.rs to the Trash?" with a Move to Trash button,
  and no "irreversible" line for untracked files. Do the same for the many-files prompt when any of
  them are untracked. The strings are the workbench-git-stage-* messages in
  crates/fe-workbench/l10n/en-US/git.ftl.
- If the Trash fails (no Trash on the volume), say so in the error and leave the file. Don't fall
  back to deleting.
- In a remote window, where there's no local Trash, keep today's delete and its wording, and note
  that in Implementation notes.

## Tests

A new test file `crates/fe-workbench/src/git_stage_trash_tests.rs`, declared from git_stage.rs under `#[cfg(test)]` (so this card shares no test module list with T2588/T2589), using fe-project's test trash (`fs_ops` test-support `trashed`):
- discarding an untracked file moves it to the Trash and the file is gone from the folder;
- discarding a mix of tracked and untracked files restores the tracked ones and trashes the others;
- the prompt for an untracked file says Move to Trash, not that it's irreversible.

T2253 (lent to argon, waiting on a person) and T2072 (waiting on T2071 in the inbox) also touch
git_stage.rs and git.ftl. They're stuck, so this card doesn't wait on them.

## Implementation notes

- Reused `fe_project::fs_ops::trash` and its test trash (`fs_ops::testing::trashed`), and the
  `tests::{git, draw, toasts, trust, no_servers, ssh}` helpers.
- A remote window has no local Trash, so it keeps today's delete (`Repo::discard`) and its wording.
- An untracked file goes to the Trash after the tracked ones are restored. If the Trash fails, the
  toast says why and the file stays; nothing is deleted instead.
- Updated the old prompt wording asserted in `git_panel_groups_tests.rs`.
