---
task_uid: "01ma01y2nz5cc4999q3st54k6m"
task: "T2530"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Preview: undo_tree_panel::undo_tree_preview_tests::preview_diffs_the_selected_state (selecting a row shows the unified diff of Buffer::text_at against the current text, computed off the main thread; moving the selection before it lands drops the stale result; the current row shows Current state)"
    required: true
    manual: false
  - id: "C2"
    text: "Cap and conflict: undo_tree_panel::undo_tree_preview_tests::a_long_diff_ends_in_more_lines (more than 1,000 diff rows end in an N more lines row) and undo_tree_panel::undo_tree_preview_tests::a_conflicting_state_shows_its_message (text_at failing shows its message)"
    required: true
    manual: false
  - id: "C3"
    text: "Reuse: the rows are commit_diff's Line model built from fe_editor::text_diff::TextDiff (its builder made pub(crate), visibility only), not a second diff-to-rows routine; commit_diff_tests, commit_diff_view_tests and tests::commit_diff_b3 pass unchanged"
    required: true
    manual: false
---

# Undo Tree panel 3: a unified diff preview of the selected state against the current text under the list, off the main thread, stale results dropped, capped at 1,000 rows

# Undo Tree panel 3: a unified diff preview of the selected state under the list

Part 3 of 3 split from T2301 (full design: `rgt task show T2301`). Builds on parts 1 and 2.

## Preview

Selecting a row shows, under the list, a unified diff of that state's text (`Buffer::text_at`) against the
current text: hunks with `-` / `+` rows in the diff colours. It's computed on the background executor; a
result for a stale selection or buffer version (`history_revision`) is dropped. At most 1,000 diff rows,
then an "N more lines" row. The current state's row shows "Current state". `text_at` failing (a conflict)
shows its message instead.

## Reuse, don't copy

The rows come from `fe_editor::text_diff::TextDiff` turned into Same / Removed / Added / Hidden lines exactly
as `commit_diff.rs` does (`Diffed::new` and `lines`, with `Line` and `SideText`). Make what's needed there
`pub(crate)` (visibility only; `commit_diff.rs` is in scope for that and nothing else) and build the preview on
it. The "N more lines" row may reuse an existing more-lines string if one fits; else a new key in
`undo_tree.ftl`.

## Tests

New file `src/undo_tree_preview_tests.rs`, declared from `undo_tree_panel.rs` as
`#[path = "undo_tree_preview_tests.rs"] mod undo_tree_preview_tests;`, reusing part 1's fixtures.

## Out of scope

A split-diff tab, word-level highlights, persisting anything.

## Implementation notes

- Reused: `Diffed` / `Line` / `NotShown` / `loading()` from `commit_diff.rs` (only
  `Diffed::new` made `pub(crate)`), the `workbench-lens-notebook-more` string, and
  the diff views' colours from the pane's `EditorTheme`.
- Direction: the current text is the old side, so `−` / `+` rows are what going to
  the selected state removes and adds.
- `Diffed::new` gets an empty path, so no language is detected from a file name and
  the preview does not use its hunk symbols.
- `follow` runs while the workbench draws, when gpui drops the list's notification,
  so it defers the preview update itself.
- Follow-up: the preview replaces tabs with four spaces
  (`undo_tree_panel.rs`, `render_diff`), as `commit_diff_view.rs:1115` `detabbed`
  does (private, out of scope). Share it.
- Carried findings T2532 F2 and F4 are not fixed: the spec limits `commit_diff.rs`
  to the visibility change. The preview checks the decoded length itself, so F2
  does not apply to it.
