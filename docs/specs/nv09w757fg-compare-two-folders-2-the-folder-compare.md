---
task_uid: "01ma01ybeg1p5x1pnv09w757fg"
task: "T2532"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "tests::compare_folders::open_folder_compare_shows_the_changed_files passes: open_folder_compare(l, r) gives sections changed.txt (M), img.bin (M, header only), only_l.txt (D), only_r.txt (A) in that order, the title l ↔ r (4 files) and the line 2 modified, 1 added, 1 deleted, 1 identical; target/x and same.txt are not sections; changed.txt's rows and +/- counts show once read"
    required: true
    manual: false
  - id: "C2"
    text: "tests::compare_folders::refresh_rewalks passes: after writing r/new.txt, Refresh adds it as A and a collapsed section stays collapsed; asking again for the same pair shows the open tab"
    required: true
    manual: false
  - id: "C3"
    text: "tests::compare_folders::open_compare_takes_two_folders passes: Workbench::open_compare with two folders opens the folder compare and has_compare is true for the pair while it is open; in a remote window it refuses with open_compare's toast"
    required: true
    manual: false
  - id: "C4"
    text: "tests::compare_folders::too_many_files_fails passes: 20,001 files on one side show Too many files to compare (over 20,000) and no sections"
    required: true
    manual: false
  - id: "C5"
    text: "commit_diff_tests, commit_diff_view_tests, tests::commit_diff_b3 and tests::compare_files pass unchanged"
    required: true
    manual: false
---

# Compare two folders 2: the folder compare tab, the Graph's multi-file diff with a folders source (title, summary line, Refresh), and Workbench::open_folder_compare, which open_compare and has_compare also serve for two folders

# Compare two folders 2: the folder compare tab (the Graph's multi-file diff over two folders), Workbench::open_folder_compare and Refresh

Part 2 of 5 split from T2322 (full design: `rgt task show T2322`). Uses part 1's listing
(`folder_compare.rs`). Landed precedent: T2321 (fd5d9a226), the two-file compare.

## What's there

`commit_diff.rs` (`CommitDiff`, the model) and `commit_diff_view.rs` (`CommitDiffView`, the tab, opened by
`Workbench::open_commit_diff`): one section per changed file with change letter, path and +/- counts; texts
read lazily near the viewport (`READS`, `NEAR`); binary or over `MAX_DIFF_BYTES` shows the header alone;
sections collapse; hunk navigation (F7, Shift-F7). Today it reads a commit from a `Repo`.

## Change

- **The model's source.** Give `CommitDiff` a source: today's commit, or two folders. Change only what reads
  the listing and the texts; layout, lazy reads, collapse and navigation stay as they are. For folders the
  listing is part 1's, run on the background executor; texts are read from disk; +/- counts come from each
  section's diff once read (no `commit_stats`), and the header shows them once known. Over 20,000 files: the
  listing fails with "Too many files to compare (over 20,000)" and no sections.
- **The view.** Title "left ↔ right (N files)", each folder's name relative to the root when inside it. A line
  under the toolbar: "4 modified, 2 added, 1 deleted, 130 identical". The toolbar gains Refresh (re-walks;
  collapsed sections stay collapsed). Folders aren't watched. The commit view's commit-only items (message,
  author, parent) don't show.
- **`Workbench::open_folder_compare(left, right, window, cx)`**, pub. Asking again for the same pair shows the
  open tab. `Workbench::open_compare` given two folders calls it, and `Workbench::has_compare` is true for an
  open folder compare of the pair: then the tree's `PanelEvent::Compare`, the CLI launch, the IPC `route_diff`
  and `--wait` reach folders through what exists, with no folder path of their own (parts 4 and 5 rely on
  this). In a remote window it refuses with the toast `open_compare` shows (follow-up once remote reads go
  through `FsHost`, T2055).
- Strings in `l10n/en-US/diff.ftl`.

## Tests

New file `crates/fe-workbench/src/tests/compare_folders.rs` (declared in `src/tests/mod.rs`), with part 1's
fixture. Existing `commit_diff_tests.rs`, `commit_diff_view_tests.rs` and `tests/commit_diff_b3.rs` pass
unchanged.

## Out of scope

Open Changes on a section (part 3), the tree's items and `diff.compare_folders` (part 4), the CLI (part 5).

## Implementation notes

- **Reused.** `CommitDiff`/`CommitDiffView` as they are, with a private `Source` (`Commit { repo, commit, trust }`
  or `Folders { .. }`) in place of the model's `repo`/`commit`/`trust` fields; only the listing
  (`load_folders`/`land_folders`) and the texts (`read_folders`) branch on it. Part 1's `compare_folders` does the
  listing, on the background executor, cancelled when walked again or when the model drops. The tab search
  (`commit_diff_tab`) and tab push (`open_commit_diff`'s) are factored into `find_commit_diff_tab` and
  `push_commit_diff_tab`, which `open_folder_compare` shares. The remote refusal toast is `refuses_compare` in
  `lib.rs`, which `open_compare` and `open_folder_compare` share. The tests use `fe_test_support::draw`,
  `tests::open_root`, `open_file`, `run_command`, `toasts` and `remote_no_ai::opened`.
- **Accessors.** `CommitDiff::commit()`/`workdir()` are now `#[cfg(test)]` (the unchanged tests use them); the
  view uses `of_commit()`, `folders_of()` and `summary()`.
- **Paths.** A folders section's `path` is relative to both folders; `display_path` shows it as it is.
- **Binary and size.** A disk text is read as git reads a blob (NUL in the first 8000 bytes, lossy UTF-8 less a
  BOM), over `MAX_DIFF_BYTES` not read (checked by length first). The same rule is private in fe-git
  (`crates/fe-git/src/lib.rs:518` `is_binary`, `:512` `blob_text`) and in `crates/fe-workbench/src/chat_context.rs:238`
  (`unattachable`); a follow-up could make fe-git's public and share it (fe-git is outside this card's scope).
- **Title names.** Computed when the tab opens, from the window's root then (relative when inside it, else the
  whole path), so `tab_title` never reads the workbench.
- **Carried T2531 F2.** `folder_compare::resolve` resolves each root once; `open_under` opens files beneath the
  resolved root with `fe_project::open_file_under` (no symlink followed on the way from `/`) and checks for a
  regular file on the handle. Both the listing's byte compare and the diff's text reads use it, through the
  roots the listing resolved (`Comparison::roots`). Covered by
  `tests::compare_folders::a_folder_swapped_for_a_symlink_is_not_followed` (the right folder, and a folder above
  it, swapped for a symlink after listing: the section's read fails rather than reading the destination).
- **Refresh** is a toolbar button only (no palette command, which would reach the command catalogue and user
  docs, outside this card's scope).
