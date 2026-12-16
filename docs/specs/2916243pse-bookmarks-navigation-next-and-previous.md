---
task_uid: "01m9yq5z247rbdwy2916243pse"
task: "T2522"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::bookmark_navigation::next_and_previous_cross_files_and_wrap passes: bookmarks in a.txt and b/c.txt are visited in path then line order from the caret, opening b/c.txt and wrapping; a missing file is skipped"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::bookmark_navigation::go_to_bookmark_lists_matches_and_opens passes: bookmarks.list lists setup (name) and an unnamed one by its line text with path:line, typing narrows by name, path and text, the selected row previews, Enter opens the file at the line"
    required: true
    manual: false
  - id: "C3"
    text: "fe-keymap test bookmark_keys passes for the bindings shipped (alt-cmd-k/j/l on macOS, ctrl-alt-k/j/l elsewhere, in editor; the close-out names any left unbound for a clash); fe-gpui command_tests, keymap_tests and vim tests pass"
    required: true
    manual: false
  - id: "C4"
    text: "command_catalog_tests and typed_command_ids_tests list bookmarks.next, previous and list; cargo nextest run -p fastedit --test user_docs_fresh passes; editing.md has a Bookmarks section saying how they differ from vim marks"
    required: true
    manual: false
---

# Bookmarks navigation: Next and Previous Bookmark across files with wrap, a Go to Bookmark… fuzzy picker with preview, and VS Code's default keys (bookmarks 3)

# Bookmarks: next/previous, Go to Bookmark picker and default keys

Split from T2324 (see its "Commands" section). On bookmarks 2's store:
- bookmarks.next / bookmarks.previous: path then line order from the caret,
  wrapping, opening a file that isn't open, skipping missing files.
- bookmarks.list, "Bookmarks: Go to Bookmark…": a picker in
  bookmarks_picker.rs, rows the name (else the line's text) then path:line
  dimmed; fuzzy over name, path and text. Reuse: quick_open's matcher, the
  HarpoonPicker row shape and missing-file dimming (harpoon.rs), and
  symbol_picker's preview (observe_self on the Picker; see T1315 notes).
- Keys as VS Code's Bookmarks extension, if free in `editor`: macOS
  alt-cmd-k / alt-cmd-j / alt-cmd-l, else ctrl-alt-k / ctrl-alt-j /
  ctrl-alt-l for toggle / previous / next (alt-cmd-l is Find in Selection
  only in find_bar). Ship a clashing one unbound and say so. A new binding
  needs one-line entries in fe-gpui command_tests.rs, keymap_tests.rs and
  vim/tests.rs, and keyboard-shortcuts.md regenerated (gen_user_docs).
- editing.md: a short Bookmarks section, including how they differ from vim
  marks (no letters, named, saved, visible, vim off too).

## Implementation notes

- **Next/Previous** (`Workbench::go_to_next_bookmark`, bookmarks.rs): the
  list is `BookmarkStore::listed`, with the active editor's file's rows
  taken from its own buffer (`bookmarks_in`), sorted by (path, line); a
  missing file is checked with `exists()` once per file as candidates are
  walked. Opening goes through `Workbench::open_document_at`, so it's a jump
  back returns from. No bookmark to go to (none, all gone, no root) says
  "No bookmarks to go to". The shared listing is
  `Workbench::bookmarks_from_caret`, which the picker uses too.
- **Picker** (bookmarks_picker.rs): reused the pickers' shared pieces rather
  than copying: `RowPreview` (buffer_lines_picker.rs, the symbol picker's
  preview factored out, followed through `observe_self` on the Picker) and
  the todo/diagnostics pickers' shape (label, then `path:line` dimmed), the
  harpoon picker's missing-file dimming (opacity 0.55) and the Bookmarks
  view's strings for no root / none / no matches / "(deleted)". As in the
  todo, diagnostics and Ask pickers, only a bookmark in the active editor's
  file previews; one in another file previews nothing rather than opening
  it.
- **Matcher:** quick open's own ranking is `fe_project::FinderIndex`, a
  path index (file-name bonuses, a project walk), not a matcher over
  arbitrary rows. Every other picker in fe-workbench matches through
  kiln-shell's `FilteredRows` (subsequence, ignoring case), so this one
  does too, over
  "label path [text of a named one]".
- **Keys:** all three shipped (alt-cmd-k/j/l on macOS, ctrl-alt-k/j/l
  elsewhere, context `editor`); none clashed in `editor`. Only
  `keymap_tests.rs` needed a line (`bookmarks.` in the workbench-owned
  prefixes); `command_tests.rs` and `vim/tests.rs` pass unchanged, since an
  `editor`-context binding counts as the editor's own there.
- **Out-of-scope edits** (each a pin of the keys as free):
  `crates/fe-keymap/tests/find_in_selection_keys.rs` asserted alt-cmd-l
  does nothing in an editor (now Next Bookmark on macOS), and
  `crates/fe-workbench/src/tests/activity_rail.rs` rebinds `search.show` to
  alt-cmd-j in a user keymap to test the tooltip; with that key now
  Previous Bookmark in `editor` the tooltip keeps ⇧⌘F, so the test uses
  alt-cmd-u.
  Also `crates/fe-gpui/src/tests.rs`: `bindings_are_all_tested` lists
  every `editor` binding's keys, so the three keys are in its `DEDICATED`
  list, pointing at bookmark_keys and tests::bookmark_navigation.
