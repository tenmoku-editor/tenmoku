---
task_uid: "01m93x4zrdd8y0k2y222nsab1z"
task: "T826"
rev: 3
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T740 (follow-up of Mac T2084)

Findings of the review of T740 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-project/tests/fs_ops_undo.rs:177: The full identity comparison fixes in_trash itself, but the new test stops at that method and does not cover the undo state transition requested in the previous finding. It therefore does not establish that a replacement is reported missing and the unusable undo operation is discarded.
  fix: Add an undo-level test that substitutes a record with the same device and inode but a different birth time, exercises the failed restore, and verifies the resulting undo state.
  instances: crates/fe-project/tests/fs_ops_undo.rs:177

- F2 medium crates/fe-project/tests/fs_ops_undo.rs:132: The filesystem reproduction still does not assert inode reuse and a different birth time: assert_ne on the full identity also passes when the inode changes. Thus it can pass on the old implementation, including on tmpfs, and placing it under CARGO_TARGET_TMPDIR does not guarantee the intended filesystem or allocation. The deterministic test exercises only the first restore check, so it does not independently protect the staged and published checks.
  fix: Make the identity preconditions explicit for the filesystem reproduction, and add deterministic coverage of differing birth times at each restore check without depending on inode allocation.
  instances: crates/fe-project/tests/fs_ops_undo.rs:20, crates/fe-project/tests/fs_ops_undo.rs:132, crates/fe-project/tests/fs_ops_undo.rs:161

## Implementation notes

- F2: `restore`'s three checks go through `restore_sees` (fs_ops.rs), where a
  unit test can have the next one find another birth time, same device and
  inode. One test per check in `undo_race_tests`, set off with the existing
  `race_tests::at` points. Weakening any one check to device and inode fails
  its test.
- F2: the filesystem reproduction is now its own Linux test
  (`a_file_re_created_with_a_reused_inode_is_not_restored`). It asserts the
  reused inode and the different birth time, and prints "skipped" and passes
  where the file system won't give them.
- F1: two panel tests in `fe-workbench/src/tests/project_undo.rs` trash
  through an `FsHost` wrapper (`Reborn`) that gives the record another birth
  time, as it's trashed or as it's restored (the failed restore), undo, and
  check the toast, the history depth and that the older step undoes next.
  `a_host_says_an_entry_born_at_another_time_is_not_in_the_trash`
  (fs_ops_undo.rs) covers the host's answers on every platform.
- Limit: `project_undo` is compiled only on macOS (`tests/mod.rs`, and
  `history_depth`'s cfg in project_panel_undo.rs, both outside scope), so the
  Linux gate doesn't build or run the two panel tests. Both passed on Linux
  with those two cfgs lifted locally; they weren't run on macOS. The module's
  other tests weren't all passing that way (`cmd-z` is bound on macOS only).
- `Reborn` is a new delegating `FsHost`: the existing ones (host_set.rs
  `Recording`, remote_window.rs `Mapped`) are private to their modules, outside
  scope, and don't alter trash records.
- Reused: `born_at_another_time`, `trash_one`, `identity` (fs_ops_undo.rs),
  `race_tests::at`/`reached`, `open_with_hosts`,
  and project_undo.rs's own helpers (`open` now goes through `open_on`).
