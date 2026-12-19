---
task_uid: "01ma5rn7e5qqpkp2fptmk6r8pb"
task: "T565"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::find_bar_dismiss::escape_in_the_editor_closes_the_find_bar and escape_in_vim_normal_mode_closes_the_find_bar pass"
    required: true
    manual: false
  - id: "C2"
    text: "Escape in vim insert mode only leaves insert mode, and Escape with a completion popup open closes the popup first; tests in find_bar_dismiss.rs pass"
    required: true
    manual: false
  - id: "C3"
    text: "the find bar has a close button named Close with the tooltip Close (Escape), and clicking it closes the bar"
    required: true
    manual: false
  - id: "C4"
    text: "the fe-gpui keymap pin tests and the generated keyboard-shortcuts.md match the keymap"
    required: true
    manual: false
---

# The find bar closes with Escape from the editor (vim NORMAL mode too) and has a close button; find.close works while the bar is open (Mac T2617)

## Problem

USER-reported 12-18 (screenshot): the find bar can't easily be dismissed. After a vim `/` search,
focus is back in the editor (NORMAL mode) and the bar stays open. Escape does nothing, and the bar
has no close button.

- `escape` -> `find.close` is bound only in the `find_bar` context
  (crates/fe-keymap/keymaps/fastedit.toml ~2117-2119).
- The `find.close` command itself has `context = "find_bar"` (crates/fe-workbench/src/find_commands.rs
  ~53), so the palette can't close the bar from the editor either.
- The bar's buttons (crates/fe-workbench/src/find_bar.rs ~995-1117) are case, whole word, regex,
  find in selection, previous and next, and the replace chevron. There's no close button.

## Fix

- Escape in the editor closes an open find bar when nothing nearer wants it (VS Code's behaviour):
  - With vim off, Escape closes it.
  - With vim in NORMAL mode and no pending operator, count or other Escape use (a popup, a
    selection, a multi-cursor), Escape closes it.
  - Other Escape uses keep priority, and Escape in insert or visual mode still leaves that mode
    first.
  - Use the shared key matcher (see `Keys outside the editor context`, T1007) and mind the lone-Escape
    chord delay (T1173).
- `find.close` is available whenever the pane's bar is open, not only with focus in it.
- Add a close button (an X icon, tooltip "Close (Escape)", accessible name "Close") at the bar's
  right end, using the same IconButton as the others.
- If the keymap changes, the three fe-gpui keymap pin tests and the generated
  docs/user/src/reference/keyboard-shortcuts.md change with it.

## Tests

Regression tests, in a new `crates/fe-workbench/src/tests/find_bar_dismiss.rs` declared from
`src/tests/mod.rs`, using base APIs only (open the bar with `find.open` or vim `/`, focus the editor,
press keys, read whether the bar is open):
- `escape_in_the_editor_closes_the_find_bar`
- `escape_in_vim_normal_mode_closes_the_find_bar`

Also, not regression tests:
- Escape in vim insert mode only leaves insert mode.
- Escape with a completion popup open closes the popup first.
- The close button closes the bar.
