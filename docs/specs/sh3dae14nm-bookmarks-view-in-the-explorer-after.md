---
task_uid: "01m8teatva7egqagsh3dae14nm"
task: "T2325"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::bookmarks_view::the_view_lists_bookmarks_by_file passes: bookmarks on b.txt line 2 (two) and a.txt lines 9 and 3 show as a.txt (3, 9) then b.txt (two, 2); toggling one in an editor adds its row and typing a line above it updates its line"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::bookmarks_view::clicking_opens_and_rename_and_remove_work passes: Enter on a.txt:9 opens it with the caret on row 8; F2, end, Enter names it; Delete removes it and the editor's glyph goes"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::bookmarks_view::filtering_narrows_the_rows and ::show_expands_and_focuses pass: typing two leaves b.txt's row alone and Escape restores all; bookmarks.show expands the collapsed view and focuses its first row"
    required: true
    manual: false
  - id: "C4"
    text: "explorer_views_tests pass for three views (Folders, Structure, Bookmarks collapsed at first) and a layout saved with two views loads with Bookmarks collapsed; command_catalog_tests and typed_command_ids_tests list bookmarks.show; cargo nextest run -p fastedit --test user_docs_fresh passes"
    required: true
    manual: false
---

# Bookmarks view in the Explorer, after Structure: every bookmark grouped by file with its name or line text and line, click to go, F2 to rename, Delete to remove, type to filter, and Bookmarks: Show Bookmarks

# A Bookmarks view in the Explorer: every bookmark by file, to go to, rename, remove and filter

User request (2026-12-02): "Named bookmarks with a list panel." The bookmarks
card adds the store, commands, gutter glyph and the Go to Bookmark picker.
This card is the list panel.

## Where it goes

The Explorer is one rail button over a view container of two views
(`dock.rs` ~line 780-850; `explorer_views_tests.rs`): Folders (the tree,
always expanded, no header) and Structure (the outline, collapsed at first).
Add Bookmarks as its third view, after Structure, collapsed at first, as VS
Code's Bookmarks extension puts its view in the Explorer. This adds no rail
item: a new rail item would break the rail's pinned tests (T1804's list)
and need a new icon.

## The view

New `crates/fe-workbench/src/bookmarks_view.rs` (view id
`bookmarks_view::VIEW`):

- Header "Bookmarks" with the count, and header actions: Collapse All, and
  Clear All (`bookmarks.clear_all`, which confirms).
- One group per file (the file's icon from the installed icon set, its
  name, its folder dimmed, its count), in path order. Under each, one row
  per bookmark in line order: the name in the UI font (else the line's
  text in the code font, dimmed), then `:line` right-aligned. A missing
  file's group is dimmed with "(deleted)", and its rows can only be
  removed.
- Follows the store live: toggles, renames, edits that move lines, saves,
  other windows on the root.
- **Click / Enter** opens the file at the line (preview tab rules as the
  tree's single click). **Double-click / F2 / context menu Rename**
  renames inline (the tree's name field). **Delete / Backspace / context
  menu Remove** removes it. The context menu also has Copy Path:Line.
- **Filter**: typing while the view has focus filters by name, text and
  path, as the tree's type-to-filter does (`project_panel_filter.rs`).
  Escape clears it.
- `bookmarks.show`, "Bookmarks: Show Bookmarks", expands the view and
  focuses it, as `outline.show` does for Structure. Without a root, the
  view shows "Open a folder to keep bookmarks". In a remote window, the
  view isn't in the container.
- Keys and selection through kiln-ui's `List`, as the single-select panels
  are moving to (T2156). Each row is a list item named "<name or text>,
  <file> line <n>". Groups are named "<file>, <n> bookmarks".
- Its collapse state is saved with the layout, as Structure's is. A layout
  saved before this card loads with the view collapsed.
- Strings in `l10n/en-US/bookmarks.ftl` (the bookmarks card's) and `dock.ftl`
  for the view's title; the command's title in `commands.ftl`.

## Tests (new file `crates/fe-workbench/src/tests/bookmarks_view.rs`, declared in `src/tests/mod.rs`)

- `the_view_lists_bookmarks_by_file`: bookmarks on `b.txt` line 2 ("two")
  and `a.txt` lines 9 and 3 show as groups `a.txt` (lines 3, 9) then
  `b.txt` (`two`, line 2). Toggling one in an editor adds its row, and
  typing a line above it updates its line number.
- `clicking_opens_and_rename_and_remove_work`: Enter on `a.txt:9` opens it
  with the caret on row 8. F2, typing `end` and Enter names it. Delete
  removes it, and the editor's glyph goes.
- `filtering_narrows_the_rows`: typing `two` leaves `b.txt`'s row alone.
  Escape restores all.
- `show_expands_and_focuses`: with the view collapsed, `bookmarks.show`
  expands it and focuses its first row.
- `explorer_views_tests.rs` updated for three views (its module docs
  too). A layout saved with two views loads with Bookmarks collapsed.

`command_catalog_tests.rs` and `typed_command_ids_tests.rs` list the
command; `docs/user/src/reference/commands.md` is regenerated
(`cargo nextest run -p fastedit --test user_docs_fresh` passes).

## Implementation notes

- **Reused.** kiln-ui's `List` with `OwnedRows`/`RowsOwner` (as the
  quickfix and AI Changes panels), `ListRow`, `TextField` for the name
  field and the filter (as the Databases panel's rename and the tree's
  filter), `PopupMenu` for the right-click menu (as the Databases panel),
  `EmptyState`, `IconButton`, `Badge`, `file_icon_ref`, and
  `fe_ui::clipboard::write_text` for Copy Path:Line. `bookmarks.show` is
  declared on a type no element attaches and handled by a global listener,
  as `agent.show_audit_log` is (`agent_audit.rs`), since `Workbench`'s
  command block and its root element's handlers are in
  `workbench_commands.rs`/`workbench.rs`, outside the scope. Clear All runs
  the command's own question, factored out of `clear_all_bookmarks` into
  `Workbench::ask_to_clear_bookmarks`, so the header's button asks even
  with no file open (the command still refuses outside the project, as
  T2521's tests pin).
- **Store.** `BookmarkStore::listed` (lines as the first open buffer has
  them, so typing moves them; it doesn't touch the disk), `rename` and
  `remove` by file and line. The view looks at whether a file is gone when
  its set changes or the view is shown, not on every keystroke.
- **Header actions.** kiln-shell's `ViewContainer` gives actions only to
  its lead view, so `dock.rs` adds the view through the container (for its
  order) and then puts it in again through the container's `ViewStack`
  with `StackedView::header_actions` (the count badge, Collapse All, Clear
  All), keeping its collapse. A `ViewSpec` field for header actions in
  kiln-shell would remove that step.
- **Opening at a line** goes through the pane's own reveal (review F4):
  `Pane::open_at`, or with `workbench.preview_tabs` on the new
  `Pane::open_preview_at` (scope added by the lead; the one function, as
  T2409 also edits `pane.rs`), so a Markdown file shown rendered shows its
  source and a large file opens in its viewer at the line. The setting is
  read from the global settings, as `Workbench::preview_tabs` is private
  to the `workbench` module.
- **Keys.** Read as they go down, as `List`'s are, so the view adds no
  bindings: F2, Delete/Backspace, Left/Right on groups, Escape, and typing
  (with vim on, only `/`, as vim's `j`/`k`/`o` are the list's) opens the
  filter.
- **Pinned tests a third Explorer view changes** (scope added by the
  lead): `tests/sidebar_b3.rs`
  (`structure_shows_the_caret_symbol_when_collapsed`: the views are
  Folders, Structure and Bookmarks, Structure's header just above
  Bookmarks', which is at the foot), `tests/rail_b3.rs`
  (`a_new_language_keeps_the_rail_as_it_was`: three views' collapse) and
  `layout_compat_tests.rs` (`todays_entry_restores_and_saves_the_same`:
  the saved views include Bookmarks, collapsed).
- T2521 F4 carried to T2525 (lead).
- **Review r1.** Bookmarks carry an id for the session
  (`Bookmark::id`), by which the view's selection, name field and menu
  find theirs as lines move; `BookmarkStore::rename`/`remove` take it.
  `open_file` moved from `tests/bookmarks.rs` to `tests/mod.rs`, shared by
  both bookmark test modules (F8). The large-file test waits for the
  viewer's line in a loop of its own, as `large_file_tests.rs`'s private
  `wait_for_index` waits for its index: a shared clock-advancing wait in
  `tests/mod.rs` would serve both, `large_file_tests.rs` being outside the
  scope.
