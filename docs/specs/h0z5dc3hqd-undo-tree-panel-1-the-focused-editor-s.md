---
task_uid: "01ma01y19nc6t6grh0z5dc3hqd"
task: "T2528"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Wiring: dock::sidebar_panels_tests::each_panel_keeps_its_base_name_id_icon_and_show_command and dock::sidebar_panels_tests::each_panels_show_command_shows_it pass with an Undo Tree row (DockPanel::UndoTree, its name, id, icon, show command undo_tree.show and DockOp); undo_tree_panel::undo_tree_panel_tests::toggle_shows_and_hides (undo_tree.toggle shows it, focused, then hides it and focuses the editor) and undo_tree_panel::undo_tree_panel_tests::vim_undotree_commands (:UndotreeToggle, :UndotreeShow, :UndotreeHide, :UndotreeFocus do as their names say; other :Undotree words answer as an unknown user command); fastedit reference_pages_are_up_to_date and every_command_in_the_catalog_has_a_row pass with the new commands in docs/user/src/reference/commands.md"
    required: true
    manual: false
  - id: "C2"
    text: "Rows: undo_tree_panel::undo_tree_panel_tests::rows_show_the_tree passes for a buffer with two branches and a save: one row per node newest first then Original, each with change number, relative time (local_history_view's when/stamp, not a copy), +inserted -removed, a saved mark on the saved node and a current mark; each row's accessible name says number, time, size, saved and current"
    required: true
    manual: false
  - id: "C3"
    text: "Lanes: undo_tree_panel::undo_tree_panel_tests::graph_rows_single_line, graph_rows_two_branches and graph_rows_nested_forks pin each row's GraphRow (column, top and bottom lines) from graph_rows(\u0026UndoTree), which lays out with fe_git::graph::GraphLayout; the cell is drawn by git_log's graph_cell/paint_graph made pub(crate), with no lane layout or painter of the panel's own; git_log_tests, git_log_filter_tests and git_log_rail_tests pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "Follows the editor: undo_tree_panel::undo_tree_panel_tests::follows_the_focused_editor (switching tabs shows the other buffer's tree; an edit, undo or save refreshes it on the next frame; a non-text tab shows the empty-state line)"
    required: true
    manual: false
  - id: "C5"
    text: "Rows are a kiln-ui List (T2156) with no selection or key code of the panel's own; local_history_view's when, stamp and restore_edits are pub(crate) and local_history_view_tests pass unchanged"
    required: true
    manual: false
---

# Undo Tree panel 1: the focused editor's undo tree in the sidebar, one row per change with branch lanes (the git Graph's layout and painter), change number, time ago, size, saved and current marks; Toggle/Show Undo Tree and :UndotreeToggle/Show/Hide/Focus

# Undo Tree panel 1: the panel, its rows and lanes, following the focused editor; Toggle/Show Undo Tree and :Undotree commands

Part 1 of 3 split from T2301 (its rev 3 spec is the whole design: `rgt task show T2301`). User request
(2026-12-02): "Can we create an undo tree view like nvim?" The model landed in T2387 (`Buffer::undo_tree`,
`UndoTree`, `UndoNode`, `history_revision`), T2300 and T852. This part shows the tree; part 2 adds Enter /
Shift-Enter / q / Escape, part 3 the diff preview.

## Where it goes

A sidebar panel wired exactly as Lean Goals was (T2188, 86e129764): `undo_tree_panel.rs` with `SIDEBAR` (id,
name, icon, show command, `DockOp`), `dock.rs` `PANELS`/`DockPanel`/`dock_item!`, the `lib.rs` mod line, the
`workbench.rs` follow-each-frame hook (beside `follow_lean_goals`), `workbench_commands.rs` commands,
the `sidebar_panels_tests.rs` table row, `commands.ftl`, its own `undo_tree.ftl` registered in `l10n.rs`,
and regenerated `docs/user/src/reference/commands.md`. Not always on the rail; joins it once shown. Icon
`Icon::Undo` (kiln-ui has it).

- `undo_tree.toggle` "Toggle Undo Tree" (palette, no default binding) and `undo_tree.show` "Show Undo Tree"
  (focuses it).
- Vim: `:UndotreeToggle`, `:UndotreeShow`, `:UndotreeHide`, `:UndotreeFocus` arrive as `HostCommand::User`;
  `vim_host.rs` routes these four before `git_commands::ex_command`. Any other `:Undotree…` answers like an
  unknown user command. Hide focuses the editor.

## What it shows

It follows the focused text editor (as Lean Goals follows the active editor), for that editor's origin, and
refreshes when the buffer's `history_revision` changes or another editor gains focus. No text editor: an
empty-state line (kiln-ui `EmptyState`).

- One row per node, newest change number first, "Original" (the root) last. Each row: the graph cell, the
  change number, how long ago, `+N −M` (UndoNode inserted/removed bytes), a saved mark when `saves` (or the
  root's `root_saves`) is non-empty, and a mark on `current`.
- The lanes: `graph_rows(&UndoTree) -> Vec<GraphRow>` is a pure fn that feeds the nodes, newest first, to
  `fe_git::graph::GraphLayout::push` (id = seq, parents = [parent]; the root has none). It is the git Graph's
  layout, not a new lane algorithm. Draw the cell with `git_log.rs`'s `graph_cell`/`paint_graph` and
  `GraphColors` (make them `pub(crate)`; `RowsProbe` stays git_log's, e.g. an optional/default probe), not a copy.
- Time: `local_history_view.rs`'s `when` and `stamp` (relative under a day, then the stamp), made reachable
  (`pub(crate)`, and the `mod local_history_view` declaration in `workbench_commands.rs` `pub(crate)`). In the
  same change make `restore_edits` `pub(crate)` too, as part 2 uses it.
- Rows are a kiln-ui `List` (T2156): no selection or key code of the panel's own. Each row's accessible name
  says change number, time, size, saved and current in words.

## Tests

`src/undo_tree_panel_tests.rs`, declared from the panel as `#[path = "undo_tree_panel_tests.rs"] mod
undo_tree_panel_tests;` (Lean Goals' pattern), plus the existing `sidebar_panels_tests.rs` table. Lean: a
handful of GPUI tests and the pure `graph_rows` tests.

## Out of scope

Enter / Shift-Enter / q / Escape (part 2), the preview (part 3), persisting anything, other origins' trees,
screenshot goldens.

## Implementation notes

- **Reused, not copied.** The wiring is Lean Goals' (T2188): `SIDEBAR`, `PANELS`, `dock_item!`, `Dock::set_undo_tree`
  beside `set_lean_goals`/`set_databases`, `LAZY_TOOLS`, the follow-each-frame hook beside `follow_lean_goals`. Rows
  are kiln-ui's `List` over `OwnedRows`/`ListRow` (as `git_history.rs` and `bookmarks_view.rs` use them), the empty
  state kiln-ui's `EmptyState`. Lanes: `fe_git::graph::GraphLayout` fed nodes newest first (id = seq, parents =
  [parent]; the root none), drawn by `git_log.rs`'s `graph_cell` (and through it `paint_graph`) with `GraphColors`
  and the default `RowsProbe`; `graph_cell`, `paint_graph`, `cell_lanes` and `RowsProbe` are now `pub(crate)`. Time:
  `local_history_view.rs`'s `when` and `stamp`, made `pub(crate)` with `restore_edits` and the `mod` line. Hiding
  goes through `Workbench::hide_bottom_tool` (which hides a sidebar-placed tool too) and `tool_shown`, as
  `quickfix.toggle` does.
- **Follows the active editor** (`Workbench::active_editor`, as Lean Goals does): while the panel has focus the
  editor doesn't, so "focused" means the one the active pane shows. The tree is the user's
  (`Origin::User`): `EditorModel` has no public origin accessor (fe-editor is out of scope), and its own edits are
  the user's outside a `with_origin` scope.
- **Refresh key**: buffer id, `history_revision`, and how many `BufferEvent::Saved` the panel has drained from a
  subscription to the active buffer (as `lsp.rs` and `pane.rs` subscribe for saves), as a save doesn't change the
  revision; a save of an already-clean state changes neither `is_dirty` nor the disk stamp (review F2). The tree is
  read only while the panel shows.
- **`:Undotree…`**: the four route at the top of `run_host_command` in `vim_host.rs`, before the
  diff-side/commit-box owner dispatch and `git_commands::ex_command`, so they work from any editor (review F1), only
  with no bang, range or arguments; anything else (`:UndotreeFoo`, `:UndotreeShow!`, `:UndotreeShow now`) falls
  through and answers `E492`. `:UndotreeShow` and `:UndotreeFocus` both show and focus, as `undo_tree.show` does;
  Hide and the toggle's hide go through `hide_bottom_tool`, which moves focus that was in the panel to the active
  editor and leaves focus elsewhere where it is.
- **Tests reuse** `fe_test_support::draw` (review F3) and `git_diff_tests`' `fixture`, `window` and
  `open_head_diff` for the diff-side and commit-box case.
- **For a follow-up:** `undo_tree.ftl`'s `workbench-undo-tree-time` repeats the `$ago` selector of
  `navigation.ftl`'s `workbench-navigation-local-history-row` (navigation.ftl:182). A shared Fluent term (e.g.
  `-ago`) in navigation.ftl would let both use it; navigation.ftl was out of scope.
