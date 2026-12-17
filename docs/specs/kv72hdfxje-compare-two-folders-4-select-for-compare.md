---
task_uid: "01ma01ycr9jdtyp8kv72hdfxje"
task: "T2534"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "tests::compare_folders_entry::tree_pairs_folders passes: the tree offers Compare with Selected on a folder after Select for Compare on another folder, and not on a file (nor a folder after a file); Compare Selected with two folders opens the folder compare"
    required: true
    manual: false
  - id: "C2"
    text: "tests::compare_folders_entry::compare_folders_command passes: diff.compare_folders asks for two folders, left then right, and opens their folder compare; in a remote window neither the command nor the tree's items are offered"
    required: true
    manual: false
  - id: "C3"
    text: "command_catalog_tests and typed_command_ids_tests list diff.compare_folders; cargo nextest run -p fastedit --test user_docs_fresh passes; tests::compare_files passes unchanged"
    required: true
    manual: false
---

# Compare two folders 4: Select for Compare, Compare with Selected and Compare Selected on folders in the project tree, and Compare Folders… (diff.compare_folders) with two folder pickers, local windows only

# Compare two folders 4: Select for Compare and Compare with Selected on folders in the project tree, and Compare Folders… (diff.compare_folders)

Part 4 of 5 split from T2322 (full design: `rgt task show T2322`). Builds on part 2, where
`Workbench::open_compare` with two folders opens the folder compare.

## Change

- **The tree.** Select for Compare, Compare with Selected and Compare Selected (from T2321) now show on folders
  too, pairing a folder only with a folder (a file only with a file, as now). The tree's existing
  `PanelEvent::Compare` reaches `open_compare`, which opens the folder compare; no new route.
- **`diff.compare_folders`, "Compare Folders…".** Two folder pickers, left then right: the system folder
  dialog as File > Open Folder uses (`OpenOp::Folder`), or QuickOpen's folders, whichever exists to reuse;
  no new picker. Then `Workbench::open_folder_compare`. Not offered in a remote window (its command context
  excludes remote windows, and the tree's items don't show there).
- Strings in `l10n/en-US/project.ftl`; the title in `commands.ftl`; `docs/user/src/reference/commands.md`
  regenerated.

## Tests

New file `crates/fe-workbench/src/tests/compare_folders_entry.rs` (declared in `src/tests/mod.rs`), reusing
`tests/compare_folders.rs`'s fixture and `tests/compare_files.rs`'s tree helpers rather than copies.
`command_catalog_tests.rs` and `typed_command_ids_tests.rs` list the command.

## Implementation notes

- **Tree.** `project_panel.rs`: the compare items work on an entry of either kind. `compare` remembers
  `(path, is_folder)`, and a pair must be of one kind (`compare_rel` replaces `file_rel`).
  `project_panel_menu.rs`: the compare group moved from `FILE_HEAD` into `FOLDER_ITEMS`, after New File and
  New Folder, so a file's menu is unchanged. `kept` drops the group's separators when none is offered.
- **A folder gets Select for Compare only while the tree shows another folder.** `tests::compare_files`
  (`the_menu_leaves_out_what_would_do_nothing`: "A folder gets none of them", on its lone folder `d`) and
  `tests::project_menu` (`FOLDER_MENU` on the lone folder `src`) both pin a lone folder's menu without the
  compare items. C3 needs `compare_files` to pass unchanged. With no other folder there's nothing to pair
  the folder with, so the item is left out, as other items that would do nothing are.
- **Compare Folders….** `Workbench::pick_folders_to_compare` (folder_compare.rs) shows the open panel twice,
  with `OpenOp::Folder.prompt()` and its button retitled "Compare as Left" and then "Compare as Right". It
  then calls `open_folder_compare`. A failed panel gets Open Folder's toast (`open_panel_failed`). It has
  no `prompting` guard like `prompt_open`'s: that field is private to `workbench.rs`, which is outside
  scope, and Add SQLite Database has no guard either. In a remote window the command context hides it, and
  run anyway it gets `refuses_compare`'s notice.
- **Reused.** `compare_folders.rs`' `folders`/`workbench`/`settle`/`active_view` plus `views` and `title`,
  now `pub(super)`. `compare_files.rs`' `offered` and its three id constants, now `pub(super)`: a
  visibility-only change outside scope, with no test changed. `remote_no_ai::{opened, palette_ids}`, and
  `tests/mod.rs`' row and menu helpers.
- C2's remote half is the separate test `compare_folders_not_offered_in_a_remote_window`, since one gpui
  test can't easily hold a local and a remote window.
- `docs/user/src/reference/commands.md` was edited by hand: one row, in the generator's format.
