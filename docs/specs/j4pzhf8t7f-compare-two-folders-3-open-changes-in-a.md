---
task_uid: "01ma01yc3ghdvwd2j4pzhf8t7f"
task: "T2533"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "tests::compare_folders_open_changes::open_changes_opens_the_pair passes: Open Changes on changed.txt's header opens a two-file compare whose right side edits r/changed.txt (typing there changes the file's buffer)"
    required: true
    manual: false
  - id: "C2"
    text: "tests::compare_folders_open_changes::a_commit_has_no_open_changes passes: a commit diff's section headers offer no such menu; commit_diff_view_tests and tests::commit_diff_b3 pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "The menu is kiln-ui's PopupMenu, with focus returning to the tab when it closes"
    required: true
    manual: false
---

# Compare two folders 3: Open Changes in a folder compare section header's menu opens that pair as a two-file compare whose right side can be edited

# Compare two folders 3: Open Changes on a folder compare's section opens that pair as an editable two-file compare

Part 3 of 5 split from T2322 (full design: `rgt task show T2322`). Builds on part 2's folder compare tab.

## Change

A section header in a folder compare gets a menu (right-click on the header) with "Open Changes", which opens
that pair as a two-file compare through `Workbench::open_compare(left, right)`, whose right side can be edited.
An added or deleted section opens its one side as `open_compare` does for a missing side, or the item is
disabled there: pick one and say which in the implementation notes. A commit's sections offer no such menu
(unchanged).

Reuse kiln-ui's `PopupMenu` (`kiln/crates/kiln-ui/src/popup_menu.rs`; host-owned state, focus returns to the
opener) for the menu, not a positioned div. Strings in `l10n/en-US/diff.ftl`.

## Tests

New file `crates/fe-workbench/src/tests/compare_folders_open_changes.rs` (declared in `src/tests/mod.rs`),
reusing `tests/compare_folders.rs`'s fixture (make it `pub(super)`) rather than a copy.

## Implementation notes

- An added or deleted section's Open Changes is disabled: `open_compare` errors on a missing side.
- Reused: kiln-ui `PopupMenu` (as `databases_panel.rs` hosts it), `Workbench::open_compare`, the
  `compare_folders.rs` fixture, `git_diff_tests::sides`, `tests::{committed_repo, git, open_file}`.
- The menu opens by right click only, as the spec says: no key or command opens it.
- T2532 F1 fixed: Refresh clears the cached row widths (`refresh_measures_the_new_lines`).
- T2532 F3 left: the folder fixture and `write` in `src/tests/compare_folders.rs` still copy
  `src/folder_compare_tests.rs:14` and `:38`. The second file is outside this task's scope; both
  should use one helper in test support. Follow-up.
