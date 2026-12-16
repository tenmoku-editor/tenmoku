---
task_uid: "01ma01yasv5s0dv9jgamfxj9jk"
task: "T2531"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "folder_compare::folder_compare_tests::pairs_files_by_path passes: l/ and r/ (same.txt identical, changed.txt different, only_l.txt, only_r.txt, an ignored target/x on both sides, a differing binary img.bin) list changed.txt M, img.bin M, only_l.txt D, only_r.txt A in that order with 1 identical; target/x and same.txt are not entries"
    required: true
    manual: false
  - id: "C2"
    text: "folder_compare::folder_compare_tests::same_length_different_bytes_is_modified and folder_compare::folder_compare_tests::cancel_stops_the_walk pass"
    required: true
    manual: false
  - id: "C3"
    text: "folder_compare::folder_compare_tests::over_20000_files_is_an_error passes: 20,001 empty files on one side give the too-many-files error and no entries"
    required: true
    manual: false
  - id: "C4"
    text: "The walk is fe_project::FinderIndex::walk's, with no walker of the module's own"
    required: true
    manual: false
---

# Compare two folders 1: the folder listing, walking both with FinderIndex::walk and pairing files by path into added, deleted and modified (identical counted), over 20,000 files an error

# Compare two folders 1: the folder listing (pair two folders' files by path into added, deleted and modified; identical counted)

Part 1 of 5 split from T2322 (full design: `rgt task show T2322`). User request (2026-12-02): "two folders
side by side reusing the existing git diff view." This part is the model's listing only, no UI; part 2 shows
it in the Graph's multi-file diff tab.

## Change

New `crates/fe-workbench/src/folder_compare.rs` (mod line in `lib.rs`): a sync fn, meant for the background
executor, that lists two folders and pairs them:

- Walk each folder with `fe_project::FinderIndex::walk(root, cancel, sink)`, as quick open does, so
  `.gitignore` and `files.exclude` hold. No walker of its own.
- Pair by relative path. Only on the left is deleted (D), only on the right is added (A), on both with
  different bytes is modified (M; compare by length, then bytes, streaming, not reading whole files twice).
  Identical files aren't entries but are counted. Entries in path order. A binary file is just an entry; part 2
  decides how it shows.
- More than 20,000 files on either side: an error (a type part 2 turns into "Too many files to compare (over
  20,000)"), no entries. Stop walking once over.
- The cancel flag stops the walk and the comparing.
- No rename detection (known limit).

## Tests

New file `src/folder_compare_tests.rs`, declared from `folder_compare.rs` as
`#[path = "folder_compare_tests.rs"] mod folder_compare_tests;`. Fixture: `l/` and `r/` with `same.txt`
identical, `changed.txt` different, `only_l.txt`, `only_r.txt`, an ignored `target/x` on both sides, and a
differing binary `img.bin`. The 20,001-file case builds empty files in a temp dir; keep it fast.

## Implementation notes

- Reused `fe_project::FinderIndex::walk` for listing and `fe_git::ChangeKind`
  for each entry's kind. The crate had no streaming file comparison to reuse.
- The walk applies ignore files (`.gitignore`, `.ignore`, git's excludes) and
  skips symlinks. There is no `files.exclude` setting for it to apply: quick
  open has none either.
- A folder that can't be reached has no files (the walk's behaviour), so
  everything on the other side reads as added or deleted. Part 2 should check
  that both folders exist if it wants an error instead.
- A pair that can't be read is listed as modified.
- The walk has one cancel flag, and going over the limit mustn't set the
  caller's, so it gets its own, which a scoped thread sets on a cancel.
- Files are opened with `quickfix_fill::open_regular_match`, as search opens
  them.
