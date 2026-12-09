---
task_uid: "01m9cd8qrys1xrp42qs61zj12v"
task: "T2451"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui tests view::paste_text_tests pass: three carets and a three-line text pasted AsPaste get one line each and one undo removes them; AsPaste emits EditorInputEvent::Pasted and Plain doesn't; Plain puts the whole text at each caret; a read-only editor refuses"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui tests view::paste_text_tests pass: vim normal mode AsPaste of a linewise text puts it below the row and p repeats it; Plain inserts at the caret with registers unchanged and stays in normal mode; insert mode AsPaste stays in insert mode"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-gpui passes with the paste, vim put and format-on-paste tests unchanged"
    required: true
    manual: false
---

# fe-gpui: EditorView::paste_text pastes given text at every caret as Cmd-V would or as plain text, and with vim in normal mode puts it as p does

# fe-gpui: EditorView::paste_text pastes given text at every caret as Cmd-V would, or as plain text, and with vim puts it as p does

The clipboard history picker (the Paste from History card) pastes an entry that isn't on the
system clipboard. Today pasting only reads the clipboard (`editor.paste`,
vim `p`). This card adds one EditorView API that pastes given text the
same ways, so the picker doesn't write the clipboard behind the user's
back or copy the paste logic.

## What to build

In `crates/fe-gpui/src/view/host.rs`:

```rust
pub enum PasteMode { AsPaste, Plain }
/// Pastes `text` into this editor. `linewise` is the text's kind (a whole-line copy, a
/// linewise yank). Refused in a read-only editor (`refuse_edit`), as `editor.paste` is.
pub fn paste_text(&mut self, text: &str, linewise: bool, mode: PasteMode, cx: &mut Context<Self>) -> bool
```

- **`AsPaste`, vim off or in insert/replace mode**: the model path
  `editor.paste` takes (`EditorModel::paste`, `crates/fe-editor/src/lib.rs:1377`:
  one line per caret when the counts match, else the text at each caret),
  one undo step, then `emit_pasted_at` (`host.rs:201`) so the host's
  format-on-paste runs as for Cmd-V (`lsp_format_on_type.rs`). In vim's
  insert mode it splits the session as `editor.paste` does.
- **`AsPaste`, vim normal mode**: stores the text as an unnamed yank
  (`Registers::write(None, Write::Yank, Register::new(text, linewise), host)`
  on the shared registers, as a `y` would, so `p` then repeats it; with
  `clipboard=unnamedplus` that writes the clipboard too, as a yank does)
  then runs `vim.put` (`PickThen::Put('"')`'s invocation,
  `crates/fe-vim/src/ex/pick.rs`), so it lands after the caret, below the
  row when linewise, with the count and dot-repeat of `p`. Visual mode:
  `vim.visual_put`.
- **`Plain`**: the text inserted at every caret as one undo step, charwise
  whatever `linewise` says, `\r\n` as `\n`, no line distribution across
  carets, no `Pasted` event (so no format on paste); in vim normal mode it
  inserts at the caret without entering insert mode and touches no
  register.
- Returns whether it pasted. Recorded in a macro as the command it is
  (`vim.put`), not as text.

## Files

- `crates/fe-gpui/src/view/host.rs`, `crates/fe-gpui/src/vim.rs` (a
  `pub(crate)` helper writing the shared registers' unnamed yank),
  `crates/fe-gpui/src/lib.rs` (re-export `PasteMode`),
  `crates/fe-gpui/src/view.rs` (the test module line),
  `crates/fe-gpui/src/view/paste_text_tests.rs` (new)

## Precedent

`e91fdc2c8`'s fe-gpui side is the nearest clipboard change; the paste
event path is `run_command`'s (`crates/fe-gpui/src/commands.rs:628`,
`emit_pasted`), which this follows for a host-given text. Read
`crates/fe-gpui/src/view/multi_cursor_tests.rs` for multi-caret set-up.

## Reuse

`EditorModel::paste` (no new distribution logic), `emit_pasted_at`,
`refuse_edit`, `Registers::write` and `vim.put` / `vim.visual_put` (no
second put implementation).

## Tests (new file `crates/fe-gpui/src/view/paste_text_tests.rs`)

- Three carets, `"a\nb\nc"` `AsPaste`: one line each; one undo removes all.
- `AsPaste` emits `EditorInputEvent::Pasted` with the landed range; `Plain`
  emits none.
- `Plain` with three carets and `"a\nb\nc"`: the whole text at each caret.
- Read-only editor: refused, text unchanged.
- Vim normal mode, linewise `"x\n"` `AsPaste`: put below the caret's row;
  `p` again puts it again (the unnamed register holds it); `u` undoes one.
- Vim normal mode `Plain`: inserted at the caret, registers unchanged,
  still in normal mode.
- Vim insert mode `AsPaste`: inserted at the caret, still in insert mode.
