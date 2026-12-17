---
task_uid: "01ma01y1zh16nsdj4tq850x1y9"
task: "T2529"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Go to a state: undo_tree_panel::undo_tree_actions_tests::enter_goes_to_the_state (Enter runs EditorModel::undo_to: the text becomes that node's, no new node is made, the current mark moves, focus stays in the panel, and cmd-z afterwards undoes along that branch)"
    required: true
    manual: false
  - id: "C2"
    text: "A conflict changes nothing: undo_tree_panel::undo_tree_actions_tests::a_conflicting_walk_changes_nothing (an Ai edit over the path: a toast with the conflict text, text and tree unchanged)"
    required: true
    manual: false
  - id: "C3"
    text: "Restore as edit: undo_tree_panel::undo_tree_actions_tests::shift_enter_restores_as_one_edit (the buffer's text becomes the state's through local_history_view's restore_edits, one new user undo step, so one undo returns to before it)"
    required: true
    manual: false
  - id: "C4"
    text: "Keys: undo_tree_panel::undo_tree_actions_tests::q_and_escape_hide_the_panel (q with vim on, and Escape, hide it and focus the editor); navigation keys are kiln-ui List's (T2156), with no selection or key handling of the panel's own; undo_tree_panel_tests pass unchanged"
    required: true
    manual: false
---

# Undo Tree panel 2: Enter goes to the selected state as :undo N (EditorModel::undo_to), Shift-Enter restores it as one new edit, q and Escape hide the panel

# Undo Tree panel 2: Enter goes to the selected state, Shift-Enter restores it as one edit, q / Escape hide the panel

Part 2 of 3 split from T2301 (full design: `rgt task show T2301`). Builds on part 1's panel.

## USER decision (2026-12-02)

Enter walks the tree to the selected state (as nvim `:undo N` and undotree; u / cmd-z then follow that
branch); Shift-Enter applies the selected state as one new undoable edit.

## Actions

- **Enter** (the List's confirm: click, or `o` with vim on) goes to the state: `EditorModel::undo_to`, tree
  navigation, not a new edit; afterwards cmd-z / `u` walk the branch arrived on. Focus stays in the panel and
  the list reselects the new current row. A conflict (`UndoError`, e.g. an Ai edit over the path) shows a toast
  with its text (`workbench::toast`) and changes nothing.
- **Shift-Enter** "Restore as Edit": applies that state's text (`Buffer::text_at`) as one new undoable user
  edit, replacing only what differs with `local_history_view::restore_edits` (made `pub(crate)` in part 1;
  shared, not copied), computed off the main thread as `restore_local_history` does.
- **q** (vim on) or **Escape** hides the panel and focuses the editor. Every other key is kiln-ui `List`'s
  (T2156: up/down/home/end/page, j/k/gg/G with vim on); the panel adds no selection or key handling of its own
  beyond these.

## Tests

New file `src/undo_tree_actions_tests.rs`, declared from `undo_tree_panel.rs` as
`#[path = "undo_tree_actions_tests.rs"] mod undo_tree_actions_tests;`. Reuse part 1's fixtures from
`undo_tree_panel_tests.rs` (make them `pub(super)`) rather than writing new ones.

## Out of scope

The preview (part 3), persisting anything, a split-diff tab.

## Implementation notes

- Reused: part 1's test fixtures (now `pub(super)`), `local_history_view::restore_edits`,
  `EditorView::edit_and_reveal` (the restore's one user edit; with no replacements, before a walk or a
  restore, to end a vim insert session and its unused autoindent first and to scroll to the caret on the next
  frame, as fe-gpui's `changed` is crate-private), `toast`, and kiln-ui `List` with `confirm_on_click` (one
  click confirms, as the spec's "click").
- Restore as Edit leaves one caret, at the first restored change (`edit_and_reveal`'s behaviour).
- Copies to share, both homes outside this task's scope:
  - the "changed while diffing, nothing restored" toast: `local_history_view.rs:435` and
    `undo_tree_panel.rs:614`.
  - reading the shown toasts in a test: `save_commands_tests.rs:124` and the inline read in
    `undo_tree_actions_tests.rs` (`a_conflicting_walk_changes_nothing`).
