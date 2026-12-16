---
task_uid: "01m9cd8j2hs97bmtv8ef7d82f8"
task: "T2447"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::emmet_wrap pass: Hello wrapped with div.box gives \u003cdiv class=\"box\"\u003eHello\u003c/div\u003e; three selected lines wrapped with ul\u003eli* give three li, one line each; no selection wraps the caret's line"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::emmet_wrap pass: the prompt's status previews p as \u003cp\u003e…\u003c/p\u003e, an incomplete ul\u003e shows the error and enter keeps the prompt open, escape changes nothing, TSX children use className, a .css file refuses with a message, and one undo restores the text"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-emmet passes"
    required: true
    manual: false
---

# Emmet: Wrap with Abbreviation wraps the selection, or the caret's line, in an abbreviation typed in a prompt that previews the result

# Emmet: Wrap with Abbreviation wraps the selection (or the caret's line) in an abbreviation typed in a prompt, previewed as you type

"Emmet: Wrap with Abbreviation…" opens a prompt over the editor; as an
abbreviation is typed (`div.box`, `ul>li*`, `a[href=#]`), the prompt's
status line previews the result's first line; Enter replaces the selection
with the wrapped text through the snippet engine, Escape leaves the text
alone. The selected text goes inside the innermost element; with a
repeated element (`li*`) each selected line becomes one element's content,
as Emmet does. No selection wraps the caret's line (its text, trimmed).

## What to build

- `fe_emmet::wrap(abbr, content_lines, &Options)` exists from T2442
  (check it covers `ul>li*` splitting lines and `$` numbering per line; if
  T2442 left it out, add it in `crates/fe-emmet/src/markup.rs` with
  tests in a new `crates/fe-emmet/tests/wrap.rs`).
- `emmet.wrap_with_abbreviation`, "Emmet: Wrap with Abbreviation…", context
  `editor` (typed, `workbench_commands.rs`); refused with a status message
  when `syntax_at` isn't `Html`/`Jsx` (nothing to wrap in CSS), in a
  read-only editor, or with more than one selection.
- The prompt is a `Picker` with no rows (`crates/fe-workbench/src/emmet_wrap.rs`,
  a `PickerDelegate`): placeholder "Abbreviation", `status()` the first line
  of the expansion (or the parse error, short), `confirm` on Enter applies
  and is refused (stays open) while the abbreviation doesn't parse. As the
  Go to Line picker takes free text; `cx.new` per open in the modal layer,
  as `snippet_picker.rs` opens Insert Snippet.
- Applying: the selection's text (its rows' common indentation removed,
  the snippet engine adds the row's back) becomes the content;
  `insert_snippet(selection, &Snippet::parse(&wrapped))`, one undo step,
  the caret at the expansion's first stop (or after it with none).
- Docs: `docs/user/src/editing.md`, `docs/user/src/reference/commands.md`.

## Files

- `crates/fe-workbench/src/emmet_wrap.rs` (new), `crates/fe-workbench/src/emmet.rs`,
  `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/workbench_commands.rs`,
  `crates/fe-workbench/src/typed_command_ids_tests.rs`,
  `crates/fe-workbench/src/command_catalog_tests.rs`,
  `crates/fe-workbench/l10n/en-US/commands.ftl`,
  `crates/fe-workbench/l10n/en-US/editor.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/emmet_wrap.rs` (new)
- `crates/fe-emmet/src/markup.rs`, `crates/fe-emmet/tests/wrap.rs` (new, only if wrap needs work)
- `docs/user/src/editing.md`, `docs/user/src/reference/commands.md`

## Precedent

`7abe89ca8` (Insert Snippet: a picker in the modal layer that inserts
through the snippet engine into the editor it was opened from, with
`snippet_picker_tests.rs`).

## Reuse

`kiln_shell::picker::Picker` and `PickerDelegate::status` (no new prompt
widget); `snippet_picker.rs`' open/focus-back pattern; T2444's
`syntax_at`; `fe_emmet::wrap`; the snippet engine.

## Tests (new file `crates/fe-workbench/src/tests/emmet_wrap.rs`)

- Select `Hello` in HTML, wrap with `div.box`: `<div class="box">Hello</div>`.
- Select three lines, wrap with `ul>li*`: three `<li>`s, one line each.
- No selection: the caret's line is wrapped.
- Typing `p` shows `<p>…</p>` in the status; `ul>` (incomplete) shows the
  error and Enter keeps the prompt open; Escape changes nothing.
- In TSX children: `className`. In a `.css` file: refused with a message.
- One undo restores the selection's text.
