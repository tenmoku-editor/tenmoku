---
task_uid: "01m9cd8s5s80cxdktg8hgw4h08"
task: "T2452"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::clipboard_picker pass: after a copy, a cut and a vim yy the picker lists three rows newest first with their origins, typing filters them, enter pastes the selected entry at the caret and refocuses the editor, and a three-line entry goes one line per caret with three carets"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::clipboard_picker pass: shift-enter pastes without format on paste while enter formats (stand-in range formatting); alt-p pins (top row, survives eviction); secondary-backspace removes; vim normal mode enter puts a linewise entry below the row and p repeats it"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::clipboard_picker pass: opened from the terminal panel enter puts the entry on the clipboard; Clear History with a pin asks and Keep Pinned keeps it; with clipboard.history = false the picker shows the off message and no rows"
    required: true
    manual: false
  - id: "C4"
    text: "fe-gpui tests command_tests::table_is_the_only_binding_source and keymap_tests::default_keymap_matches_the_old_table pass with the secondary-alt-v and picker \u0026\u0026 clipboard_history rows"
    required: true
    manual: false
---

# Paste from History: a picker over everything copied, cut or yanked, with a preview; Enter pastes at the carets, Shift-Enter as plain text, Alt-P pins, Secondary-Backspace removes

# Paste from History: a picker over everything copied, cut or yanked, with a preview; Enter pastes at the carets, Shift-Enter as plain text, pin and remove entries

The user-facing half of the clipboard history. "Clipboard: Paste from
History…" (`secondary-alt-v`) opens a picker over T2448's history
(filled by T2449), newest first and pinned entries on top, filtered as
you type, with the selected entry previewed under the list. Enter pastes
it into the editor the picker was opened from; Shift-Enter pastes it as
plain text; Alt-P pins, Secondary-Backspace removes. Design:
`the clipboard history design (drafting notes)`.

## What to build

`crates/fe-workbench/src/clipboard_picker.rs`, a `PickerDelegate` opened
per use in the modal layer (`cx.new` and a `Palette` variant, as Go to
Symbol in File, T1315):

- **Rows** from `kiln_ui::clipboard::history(cx)` (pinned first, then
  newest first). Two-line rows as `extensions_picker.rs` draws them (design
  language "Dense two-line rows"): the entry's first non-blank line,
  trimmed, tabs shown as spaces, cut at 120 chars, with a pin glyph when
  pinned; under it, dimmed: the origin ("Copy", "Cut", "Yank \"a",
  "Delete \"1", "Terminal"), its size ("3 lines" or "42 characters") and
  age ("just now", "4 min ago", from the entry's `at`). `match_label` is
  the first line, the origin and the size.
- **Query**: `kiln_shell::picker::FilteredRows` over the entry's text (its
  first 4 KiB), the way the other pickers filter (T769); empty query shows
  all.
- **Preview** (`render_preview`, T2450): the selected entry's first 20
  lines in the editor font, monospace, long lines clipped, "+N more lines"
  when cut.
- **Keys** (`key_context` = `clipboard_history`, T2450), rows in
  `crates/fe-keymap/keymaps/fastedit.toml`:
  - `enter` (picker.confirm): `EditorView::paste_text(text, linewise,
    PasteMode::AsPaste)` (T2451) into the editor focused when the picker
    opened, then focus goes back to it;
  - `shift-enter` → `clipboard.paste_plain`: the same with
    `PasteMode::Plain`;
  - `alt-p` → `clipboard.toggle_pin` (the row stays selected, moving to or
    from the pinned group);
  - `secondary-backspace` → `clipboard.remove_entry` (the next row is
    selected).
  With no editor (opened from the terminal or a panel) Enter and
  Shift-Enter put the entry on the system clipboard instead
  (`kiln_ui::clipboard::write_text`, which moves it to the top) and say
  "Copied to the clipboard" in the status bar.
- **Commands** (typed, `workbench_commands.rs`):
  `clipboard.show_history` "Clipboard: Paste from History…" (context
  `workbench`, key `secondary-alt-v`), `clipboard.clear_history`
  "Clipboard: Clear History" (asks first when there are pinned entries:
  "Clear N pinned entries too?" Clear All / Keep Pinned / Cancel, through
  the window prompt), and the three picker commands above (context
  `picker && clipboard_history`).
- Empty history: the picker opens with the status "Nothing copied yet";
  `clipboard.history = false`: "Clipboard history is off" with no rows.
- The picker's own query input copies (Cmd-C in it) go to the history too
  (T2448 made text fields record); that's fine and needs nothing here.
- Strings in a new `crates/fe-workbench/l10n/en-US/clipboard.ftl`, listed
  in `src/l10n.rs`; command titles in `commands.ftl`.
- Docs: `docs/user/src/editing.md` (Clipboard history section),
  `docs/user/src/reference/commands.md`,
  `docs/user/src/reference/keyboard-shortcuts.md`.

## Files

- `crates/fe-workbench/src/clipboard_picker.rs` (new),
  `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/workbench_commands.rs`,
  `crates/fe-workbench/src/workbench_palettes.rs`, `crates/fe-workbench/src/l10n.rs`,
  `crates/fe-workbench/l10n/en-US/clipboard.ftl` (new),
  `crates/fe-workbench/l10n/en-US/commands.ftl`,
  `crates/fe-workbench/src/typed_command_ids_tests.rs`,
  `crates/fe-workbench/src/command_catalog_tests.rs`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/clipboard_picker.rs` (new)
- `crates/fe-keymap/keymaps/fastedit.toml`, `crates/fe-gpui/src/command_tests.rs`,
  `crates/fe-gpui/src/keymap_tests.rs`
- `docs/user/src/editing.md`, `docs/user/src/reference/commands.md`,
  `docs/user/src/reference/keyboard-shortcuts.md`

## Precedent

`7abe89ca8` (Insert Snippet: a picker in the modal layer that inserts into
the editor it was opened from); T1315 Go to Symbol in File
(`crates/fe-workbench/src/symbol_picker.rs`: per-open picker, `Palette`
variant, focus back); `77396842d` for the typed-command and keymap test
edits.

## Reuse

`kiln_shell::picker::Picker` with T2450's hooks (no second picker or
preview widget); `FilteredRows`; `extensions_picker.rs`' two-line row
layout (factor its row element into a shared `pub(crate)` helper if
copying it would be the alternative); T2451's `paste_text`; T2448's
`ClipboardHistory::{set_pinned, remove, clear}`.

## Tests (new file `crates/fe-workbench/src/tests/clipboard_picker.rs`)

- Copy `one`, cut `two`, vim `yy` on `three`: the picker lists three rows
  newest first with their origins; typing `tw` leaves `two`.
- Enter pastes the selected entry at the editor's caret and refocuses the
  editor; with three carets and a three-line entry, one line each.
- Shift-Enter pastes plain: with format on paste on (a stand-in server's
  range formatting), Enter formats and Shift-Enter doesn't.
- Alt-P pins: the row moves to the top and survives `history_max_entries`
  eviction; Secondary-Backspace removes it.
- Vim normal mode: Enter on a linewise entry puts it below the row and
  `p` repeats it.
- Opened from the terminal panel: Enter puts the entry on the clipboard.
- Clear History with a pin asks; Keep Pinned leaves only it.
- `clipboard.history = false`: no rows, the off message.

## Implementation notes

- **Reused:** kiln-shell's `Picker` with T2450's `key_context` and
  `render_preview` hooks; `FilteredRows` and `joined_label`;
  `EditorView::paste_text` (T2451); `ClipboardHistory::{set_pinned, remove,
  clear}` through `kiln_ui::clipboard::update`; `commit_rows::ago` for the
  age; `query_results_view::cut` for the 120-char cut; the status bar's
  `show_expiring` as the terminal's "copied" item uses it. Tests reuse
  `tests::{open, draw, run_command, settings_file}`, `tests::lsp::Lsp`,
  `tests::sql_run::select` and `terminal_tabs_tests::until`.
- **Extended:** `extensions_picker.rs`' two-line row is now the shared
  `pub(crate) fn two_line_row`, which both pickers draw.
- **Picker commands reach the picker through the workbench.** A typed
  command's key dispatches its typed action (kiln's `dispatch_invocation`),
  not a `RunCommand`, so the picker's `run_command` hook never sees
  `clipboard.paste_plain` / `toggle_pin` / `remove_entry`. Their workbench
  handlers hand the command to the picker showing
  (`Workbench::clipboard_picker_command`, deferred as
  `recent.open_in_new_window` is), and do nothing otherwise.
- **Secondary-Backspace's row is `picker && clipboard_history && text_input`.**
  With the spec's `picker && clipboard_history` it lost to the query input's
  own row (`text_input.clear` on macOS, `text_input.delete_word_left`
  elsewhere), whose context matches one frame deeper. The row sits after it
  in the file, so at equal depth it wins. The other two rows keep the spec's
  context; all three commands' own context is `picker && clipboard_history`.
- **Out-of-scope pin:** `crates/fe-gpui/src/vim/tests.rs`
  (`vim_layer_of_the_default_keymap`) lists the contexts of bindings dropped
  against fe-gpui's catalog, like the two in-scope pins, so it gains the two
  clipboard picker contexts too.
- **Shift-Enter test server:** the stand-in server with range formatting
  and its indent reply are written in the new test file; the similar
  `script`/`reply`/`set` helpers in `lsp_format_on_type_tests.rs`
  (lines 27, 54, 97) are private to that out-of-scope file. A follow-up
  could move them to `tests::lsp`.
