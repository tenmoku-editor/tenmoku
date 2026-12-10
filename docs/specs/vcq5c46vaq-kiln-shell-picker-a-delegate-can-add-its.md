---
task_uid: "01m9dwthzs2nfm3jvcq5c46vaq"
task: "T887"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "kiln-shell tests picker_delegate_hooks pass: a delegate's key_context reaches its keymap row (shift-enter runs its run_command) while enter still confirms; a delegate without it never sees the command; run_command returning false propagates"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-shell tests picker_delegate_hooks pass: render_preview is painted under the list for the selected row and follows select_next; nothing is drawn with no matches or with the default delegate"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p kiln-shell -p kiln-ui -p fe-workbench passes with every existing picker test unchanged"
    required: true
    manual: false
---

# kiln-shell picker: a delegate can add its own key context and commands, and draw a preview of the selected row under the list (Mac T2450)

# kiln-shell picker: a delegate can add its own key context and commands, and draw a preview of the selected row under the list

The clipboard history picker (the Paste from History card) needs keys of its own (paste as
plain text, pin, remove) and a preview of the selected entry. The kiln-shell
`Picker` has neither: commands it doesn't own propagate, and
`PaletteFrame` has no preview slot. Rather than a second picker, this card
adds three default methods to `PickerDelegate` and a `preview` slot to
`PaletteFrame`; every existing picker is unchanged until it opts in.

## What to build

In `kiln/crates/kiln-shell/src/picker.rs`, `PickerDelegate` gains:

```rust
/// An identifier added to the picker's key context (beside `picker`), so
/// keymap rows such as `context = "picker && clipboard_history"` reach it.
fn key_context(&self) -> Option<&'static str> { None }
/// A command the picker doesn't own (not `picker.*` or `text_input.*`),
/// offered to the delegate first: `true` if it handled it (it doesn't
/// propagate), `false` to propagate as now.
fn run_command(&mut self, _run: &RunCommand, _window: &mut Window, _cx: &mut Context<Picker<Self>>) -> bool { false }
/// What's drawn under the list for match `ix` (the selected one), if
/// anything: a preview. Read each frame.
fn render_preview(&self, _ix: usize, _cx: &App) -> Option<AnyElement> { None }
```

- `Picker::render` adds `key_context()` to its `KeyContext`, and passes
  `render_preview(self.selected, cx)` (when there are matches) to
  `PaletteFrame::preview`.
- `Picker::on_run_command`: when `op(run, cx)` is `None`, asks
  `delegate.run_command` before `cx.propagate()`; the pending `g` is
  dropped either way, as now. A delegate's command that changes its rows
  calls `matches_updated`, as `update_matches` does.
- `Picker::selected_id()` (the selected match's `match_id`) so a delegate
  can keep the selection on a row after removing another.
- `kiln/crates/kiln-ui/src/palette.rs` `PaletteFrame::preview(element)`: a
  region under the list, separated by the palette's divider, its height
  capped (at most 12 rows of the list's line height; content clipped, not
  scrolled), drawn only when set. Follow `docs/design-language.md` for the
  divider and padding (the palette rows, `PaletteFrame` in the spacing
  table); no new colour tokens.
- Accessibility: the preview is a `Role::Group` named by the delegate's
  `match_label` of the selected row plus ", preview" (kiln-shell l10n),
  not focusable.

## Files

- `kiln/crates/kiln-shell/src/picker.rs`, `kiln/crates/kiln-shell/l10n/en-US/kiln-shell.ftl`,
  `kiln/crates/kiln-shell/tests/picker_delegate_hooks.rs` (new; `tests/it.rs`
  lists it by itself)
- `kiln/crates/kiln-ui/src/palette.rs`

## Precedent

`5ca8eb47a` (T769: `FilteredRows` added to kiln-shell's picker, with
`tests/filtered_rows.rs`). Lint with `cargo clippy --workspace`.

## Reuse

The existing `Picker`, `PaletteFrame`, `op()` and the picker's key path
(the shared matcher sees the added context; no `on_key_down` matching of
new keys, T1007).

## Tests (new file `kiln/crates/kiln-shell/tests/picker_delegate_hooks.rs`)

Using `tests/support` (`use crate::support;`; declare no new actions in
the file):

- A delegate with `key_context = Some("demo")` and a keymap row
  `shift-enter → demo.alt` in `picker && demo`: pressing shift-enter calls
  its `run_command` with `demo.alt`; enter still confirms; a delegate
  without the context never sees `demo.alt` (it propagates).
- `run_command` returning false propagates (a parent's handler sees it).
- With `render_preview` returning text, it is painted under the list for
  the selected row and follows `select_next`; with no matches nothing is
  drawn; the default delegate draws no preview region.
- Every existing picker test passes unchanged.
