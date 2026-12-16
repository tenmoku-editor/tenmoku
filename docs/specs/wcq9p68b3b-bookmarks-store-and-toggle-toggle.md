---
task_uid: "01m9yq5x68br9f7ewcq9p68b3b"
task: "T2521"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::bookmarks::toggle_names_and_persists passes: Toggle Bookmark on row 3 of a.txt then naming it setup writes a.txt, line 4, setup to \u003cstate dir\u003e/bookmarks/\u003clayout key\u003e.json; a new workbench on the same state dir shows the Bookmark glyph on row 3 labelled Bookmark: setup and the store lists it"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::bookmarks::bookmarks_follow_edits_and_saves passes: two lines typed above move the glyph to row 5, saving writes line 6, closing unsaved after more edits keeps the saved line, undo moves it back"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::bookmarks::outside_the_root_and_remote_answer_a_message, ::clear_file_and_clear_all and ::vim_marks_are_untouched pass: untitled and outside-root files get 'Only files in the project folder can be bookmarked' and no bookmark; Clear All asks first; with vim on ma still goes to its row and :marks lists only a"
    required: true
    manual: false
  - id: "C4"
    text: "command_catalog_tests and typed_command_ids_tests list bookmarks.toggle, add_named, clear_file and clear_all; cargo nextest run -p fastedit --test user_docs_fresh passes; every line_marks and breakpoint test still passes"
    required: true
    manual: false
---

# Bookmarks store and toggle: Toggle Bookmark, Add Named Bookmark…, Clear Bookmarks in File and Clear All Bookmarks, kept on their lines by line_marks, saved per project, a Bookmark glyph in the gutter's lane; vim marks untouched (bookmarks 2)

# Bookmarks: the store, toggle/name/clear commands and the gutter glyph

Split from T2324; read its spec ("The store", "Commands", "The gutter") for
the full design. This card: BookmarkStore in bookmarks.rs, one per canonical
root shared by its windows (as BreakpointStore::for_root), built on
line_marks (bookmarks 1). Do not copy tracking code.
- Bookmark { path rel. to root, line on disk, name: Option<String>, text }.
  Persisted at <state dir>/bookmarks/<layout_key(root)>.json via write_atomic.
  A deleted file's bookmarks stay, marked missing. Renames not followed.
- Commands: bookmarks.toggle, bookmarks.add_named (name prompt: the input
  the tree's rename uses or kiln-shell's prompt; on a bookmarked row it
  renames, an empty name unnames), bookmarks.clear_file, bookmarks.clear_all
  (confirms, as Move to Trash). Context !remote. With no root, or untitled
  or outside-root files, they say "Only files in the project folder can be
  bookmarked".
- Gutter: EditorView::set_lane_glyphs with LaneGlyphKind::Bookmark, no
  on_click (a click still toggles a breakpoint), label "Bookmark: <name>"
  or "Bookmark". A breakpoint on the row draws instead.
- Strings in a new l10n/en-US/bookmarks.ftl listed in src/l10n.rs.
Not here: next/previous, Go to Bookmark picker, default keys, editing.md
(bookmarks 3); the Explorer view (T2325).

## Implementation notes

- `bookmarks.rs`: `BookmarkStore` (one per canonical root, `for_root`), on
  `line_marks::LineMarks<Note>` (name, text) through `LineMarkHost`; no
  tracking code of its own. Saved to `<state dir>/bookmarks/<layout_key>.json`
  (`{"bookmarks": [{path, line, name?, text}]}`, other keys kept) with
  `kiln_core::platform::write_atomic` on a background task; writes are
  numbered so an older one never lands after a newer one, and quit awaits
  the last. `Bookmark::missing` is computed when listed (`all()`), not saved.
- `line_marks.rs` gained `clear_file`, `disk_text`, `update_on_disk` and a
  default no-op `LineMarkHost::disk_taken` (a save or reload that didn't
  move lines on disk), so a bookmark's `text` follows saves even when its
  line number stays. Breakpoints don't implement it: their behaviour and
  tests are unchanged (all of debug_breakpoints, debug_gutter,
  debug_commands, debug_session, debug_panel and line_marks pass).
- Gutter: a per-window `BookmarkGutter` hands file editors to the store and
  sets `LaneGlyphKind::Bookmark` glyphs (no `on_click`) on store events and
  Save As; remote windows and windows with no root get none.
- Commands (`workbench && !remote`): untitled, outside-root, no-root and
  remote all toast "Only files in the project folder can be bookmarked" in
  the window that ran the command. Toggle acts on every caret's row; Add
  Named acts on the primary caret's row. Clear All asks with Move to Trash's
  button order (Cancel default). The remote case is tested only through the
  context and `Workbench::bookmark_store` returning `None` for a remote
  window; the test of that name covers untitled, outside-root and no-root.
- Reused: `disk_sync::canonicalize`, `layout_key`, `write_atomic`,
  `EditorView::set_lane_glyphs`, kiln-shell's `Picker` for the name prompt
  (the pattern of `terminal_panel.rs` `RenameTerminal` and
  `debug_session/commands.rs` `ArgsPrompt`), `window.prompt` as
  `project_panel_ops.rs` `trash_buttons`.
- Copies to share in a follow-up (debug_breakpoints.rs was out of scope):
  the per-root store registry and test-overridable state dir
  (`bookmarks.rs` `Stores`/`StateDir`/`state_dir` vs `debug_breakpoints.rs:81-106`),
  the ordered-write guard (`bookmarks.rs` `BookmarkStore::write` vs
  `debug_breakpoints.rs:179-203` `Writes`), and the per-window editor
  hand-off (`bookmarks.rs` `follow`/`BookmarkGutter::follow_editors` vs
  `debug_breakpoints.rs:725-795` `hand`). A one-row name-prompt delegate is
  now written four times (`RenameTerminal`, `ArgsPrompt`, git_stash's
  `MessagePicker`, `bookmarks.rs` `NamePrompt`); a shared text-prompt
  delegate in kiln-shell's picker would replace them.
- Review round 1: F1 the gutter shows each new buffer version again from the
  store, so a reload or multi-row replacement around a bookmark that the
  line diff keeps in place no longer leaves the glyph where its own anchor
  was swept (`tests::bookmarks::a_reload_around_a_bookmark_keeps_its_glyph`,
  with undo). F2 the name prompt closes when its editor's file, buffer or
  version changes, or the editor goes, so it never names a stale row (same
  test). F3 Clear All checks the active file as the other commands do;
  `outside_the_root_and_remote_answer_a_message` now runs all four commands
  from an untitled and an outside-root file with a project bookmark kept.
  F4 (the shared helpers) is the follow-up listed above.
