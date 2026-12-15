---
task_uid: "01m9cd8few44xvcv8rd3wnwxcs"
task: "T2445"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::emmet_tab pass: in HTML ul\u003eli*2 then tab expands, tab again moves to the second li, and tab at the end leaves the snippet; hello then tab, tab with a selection and tab with two carets indent"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::emmet_tab pass: a .css selector indents and df in a rule expands; with emmet.tab = false tab indents while the command still expands; a Rust buffer indents"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::emmet_tab pass: vim insert mode expands, vim normal mode tab runs vim's tab; with the completion menu open tab accepts its item; with ghost text shown tab accepts it"
    required: true
    manual: false
  - id: "C4"
    text: "fe-gpui tests command_tests::table_is_the_only_binding_source and keymap_tests::default_keymap_matches_the_old_table pass with the editor \u0026\u0026 emmet tab row"
    required: true
    manual: false
---

# Emmet: Tab expands an abbreviation in the editor and in vim's insert mode, and otherwise does what Tab did (snippet stop, indent, ghost text, completion, vim normal Tab)

# Emmet: Tab expands an abbreviation in the editor and in vim's insert mode, else does what Tab did

Tab after an abbreviation expands it (T2444's command), in the languages
`emmet.languages` lists, with `emmet.tab` on. Everywhere else Tab does
exactly what it does today: next snippet stop, indent, accept ghost text or
the completion menu's item, vim's normal-mode Tab. Routed through kiln's
shared key matcher by a key-context flag and a keymap row, not a side
matcher (T1007).

## What to build

- **The flag.** `crates/fe-workbench/src/emmet.rs` keeps an `emmet` key
  context flag (`EditorView::set_key_context_flag`,
  `crates/fe-gpui/src/view/host.rs:335`) on each editor whose language is
  in `emmet.languages`, with `emmet.enabled` and `emmet.tab` on; updated
  when an editor opens, its language changes (Change Language, a save under
  a new extension) and when settings reload (the `reload_*` call in
  `workbench_root.rs` that `editor.shade_embedded` uses). Follow
  `notebook.rs`' gate (`notebook.rs:720-760`: watch editors, set and clear
  the flag), not a copy of it: if that watcher is reusable as is, use it.
- **The command.** `emmet.expand_or_tab`, "Emmet: Expand Abbreviation or
  Tab", context `editor && emmet` (typed, in `workbench_commands.rs`):
  falls back to `editor.tab` (dispatched to the focused editor as a
  `RunCommand`, as `pane_toolbar.rs:179` dispatches, keeping the
  invocation's actor and source) when the editor is in a snippet session
  (`EditorModel::in_snippet`), has a non-empty selection or more than one
  caret, or T2444's `emmet::expand` returns `false`. No status message on
  the fallback.
- **The key.** In `crates/fe-keymap/keymaps/fastedit.toml`, right after the
  `editor.tab` row (line ~376), so ghost text's and the completion menu's
  `tab` and vim's normal/visual `tab` rows, later at the same depth, win
  while they apply:

  ```toml
  # Emmet (fe-workbench's emmet.rs): Tab after an abbreviation expands it;
  # anywhere else it's editor.tab.
  [[bindings]]
  keys = "tab"
  command = "emmet.expand_or_tab"
  context = "editor && emmet && (!vim.enabled || vim.mode == insert)"
  ```
- **Vim insert mode**: the expansion is a host edit, so it splits the
  insert session as other editor commands do; `.` repeats the text typed
  after it (documented as a known limit in `docs/user/src/vim-mode.md`).
- Docs: `docs/user/src/reference/keyboard-shortcuts.md`,
  `docs/user/src/editing.md` (Tab paragraph), `vim-mode.md`.

## Files

- `crates/fe-workbench/src/emmet.rs`, `crates/fe-workbench/src/workbench_commands.rs`,
  `crates/fe-workbench/src/workbench_root.rs`,
  `crates/fe-workbench/src/typed_command_ids_tests.rs`,
  `crates/fe-workbench/src/command_catalog_tests.rs`,
  `crates/fe-workbench/l10n/en-US/commands.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/emmet_tab.rs` (new)
- `crates/fe-keymap/keymaps/fastedit.toml`,
  `crates/fe-gpui/src/command_tests.rs` (the `editor && emmet` row in
  `table_is_the_only_binding_source`), `crates/fe-gpui/src/keymap_tests.rs`
  (`emmet.` among the workbench's commands bound in `editor`)
- `docs/user/src/editing.md`, `docs/user/src/vim-mode.md`,
  `docs/user/src/reference/keyboard-shortcuts.md`,
  `docs/user/src/reference/commands.md`

## Precedent

`77396842d` (notebook cells: the `notebook` key-context flag set by the
workbench, `editor && notebook` keymap rows, and the fe-gpui
`command_tests.rs` / `keymap_tests.rs` edits that come with them).

## Reuse

`EditorView::set_key_context_flag`; T2444's `emmet::expand` and
`syntax_at`; `editor.tab` itself for every fallback (no copy of its
snippet-stop or indent logic).

## Tests (new file `crates/fe-workbench/src/tests/emmet_tab.rs`)

Key presses through the real keymap (`simulate_keystrokes("tab")`):

- HTML: `ul>li*2` Tab expands; Tab again moves to the second `<li>`
  (snippet stop, not a new expansion); Tab at the end leaves the session.
- `hello` Tab in HTML text indents (unknown word), as does Tab with a
  selection, and with two carets.
- `.css` selector `di` Tab indents; inside a rule `df` Tab expands.
- `emmet.tab = false`: `ul>li` Tab indents; the command still expands.
- A Rust buffer: Tab indents (no flag).
- Vim: insert mode `ul>li` Tab expands; normal mode Tab runs vim's Tab
  (the jumplist, as today).
- With the completion menu open, Tab accepts the menu's item; with ghost
  text shown, Tab accepts it.

## Implementation notes

- Reused: `EditorView::set_key_context_flag`, T2444's `emmet::expand` /
  `syntax_at`, `editor.tab` for every fallback, and the tests' `workbench`,
  `open`, `write`, `settle`, `Lsp` and `open_at_end` helpers.
- The flag's watcher is `emmet::sync`, fed from `notebook::sync`. The
  notebook hub parses cells, so it isn't reusable as is.
- Carried F7: each window's `[emmet]` is kept from `settings_given`.
- Carried F6: PHP's `text` nodes are parsed as HTML (`in_php_html`), up to
  1 MiB.
- Carried F2: a declaration whose name has a `-`, or is a one-word property
  in `WORD_PROPERTIES`, is left alone. `fe_emmet` can't say: it expands
  `top` to `transition-property` and `margin` to `margin-inline`, which
  Emmet: Expand Abbreviation does too (follow-up in fe-emmet).
- `tests/emmet_context.rs` gained the PHP case (`--features php`).
