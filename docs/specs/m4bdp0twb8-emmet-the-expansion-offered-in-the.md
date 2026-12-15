---
task_uid: "01m9cd8gt9h08jw1m4bdp0twb8"
task: "T2446"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench tests tests::emmet_completion pass: in HTML ul\u003eli.a*2 then ctrl-space shows Emmet Abbreviation first (with a stand-in server item too), enter inserts the expansion with the caret in the first li and tab walks to the second"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::emmet_completion pass: div is offered and foo isn't; m10 in a .css rule is offered and not in a selector; not offered in TSX outside JSX, offered with className in JSX children"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::emmet_completion pass: emmet.completions = false or the language removed offers nothing while the server's item stays; typing *3 with the menu open updates the item"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests in tests::lsp_completion and extension_snippets_tests pass unchanged"
    required: true
    manual: false
---

# Emmet: the expansion offered in the completion menu as Emmet Abbreviation, first for operator abbreviations, with the expanded text as its documentation

# Emmet: the expansion offered in the completion menu as "Emmet Abbreviation", with the expanded text as its documentation

Where Emmet applies (T2444's `syntax_at`) and `emmet.completions` is on,
the completion menu offers the abbreviation before the caret expanded, as
one item, whether or not a language server runs. Accepting it inserts the
expansion through the snippet engine, so Tab walks its stops. This is one
more source in the provider that already merges the user's and extensions'
snippets into the server's list.

## What to build

- `crate::emmet::completions(cx, workbench, buffer, version, offset) -> CompletionList`
  in `crates/fe-workbench/src/emmet.rs`, worked out from the editor as it is
  when the provider's answer is first polled (as
  `extension_snippets::snippet_completions` is, `lsp.rs:3275`).
- Called from `LspHover::completions` (`crates/fe-workbench/src/lsp.rs:3253`)
  beside the snippet and ignore-file sources, its items appended the same
  way; asked when `extension_snippets::offers_snippets(&trigger)` is true
  (asked for, an incomplete list, or a word-char trigger), and always
  answered `is_incomplete = true` so typing more (`ul>li` → `ul>li*3`)
  asks again.
- The item: label the abbreviation, kind "snippet", detail "Emmet
  Abbreviation" (`editor.ftl`), `snippet: true`, edit replacing the
  abbreviation's range (`fe_emmet::extract`'s start to the caret; wider
  than the word, as `#reg` for `#region` is in `extension_snippets.rs`),
  `filter_text` the word the menu filters by, documentation the expansion
  as plain text (the snippet's text with its placeholders filled,
  `Snippet::text()`), at most 4 KiB.
- Offered only when `fe_emmet::expand` succeeds, and for a bare word only
  when `fe_emmet::is_known` (`div` yes, `foo` no).
- Order: with an Emmet operator in the abbreviation (`> + * . # { [ ^ (`,
  or a CSS value such as `m10`) the item is in group 0 and sorts before the
  server's items (a `sort_text` below theirs); a bare word is in
  `extension_snippets::SNIPPET_GROUP`, after the server's. If the menu's
  ranking can't put the operator item first within group 0, stop and say
  so (a group below the server's needs `completion_menu` changes).
- Remote windows: offered too (pure text work, no process).

## Files

- `crates/fe-workbench/src/emmet.rs`, `crates/fe-workbench/src/lsp.rs`,
  `crates/fe-workbench/l10n/en-US/editor.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/emmet_completion.rs` (new)
- `docs/user/src/editing.md`

## Precedent

`424a63ddf` (extension snippets as completion items through the snippet
engine: `lsp.rs` merge, `extension_snippets.rs`, its tests).

## Reuse

`LspHover::completions`' merge; `extension_snippets::offers_snippets` and
`SNIPPET_GROUP`; T2444's `syntax_at`; `fe_emmet`; the snippet engine for
accepting (the menu already inserts `snippet: true` items through it).

## Tests (new file `crates/fe-workbench/src/tests/emmet_completion.rs`)

With no server (and with the stand-in server `LspHover::server` gives
tests, answering one item `li`):

- HTML `ul>li.a*2` + `ctrl-space`: the menu's first item is "Emmet
  Abbreviation"; `enter` inserts the expansion, caret in the first `<li>`;
  `tab` walks to the second.
- `div`: offered (known); `foo`: not offered.
- `.css` rule body `m10`: offered `margin: 10px;`; in a selector: not.
- TSX outside JSX: not offered; in JSX children: offered with `className`.
- `emmet.completions = false` or the language removed: not offered, the
  server's item still is.
- Typing `*3` after `ul>li` with the menu open updates the item's
  documentation (asked again, incomplete list).

## Implementation notes

**Reused**: `LspHover::completions`' merge, `extension_snippets::offers_snippets`,
`SNIPPET_GROUP` and `documented` (the fenced documentation), `syntax_at`,
`fe_emmet`, `fe_editor::word_completion::is_word_char`, and the snippet engine
for accepting. `snippet_completions`' lookup of the editor to answer from is now
`extension_snippets::editor_asked_in`, shared with Emmet. The Expand command and
the item share `emmet::expansion_before`. `emmet_completion.rs` reuses
`emmet_tab`'s and `completion_as_you_type`'s helpers.

**Choices**

- Server items are in group 0, so ranking within it can't keep a server's
  better match (`lI` for the word `li`) below Emmet's. With an operator item,
  `emmet::merge` drops every other item a group instead; `LspHover::resolve`
  keeps an item's group.
- The list is incomplete wherever Emmet applies, with an item or none, so `di`
  typed on to `div` is asked again.
- An operator ends the menu's session, as any char of no word does.
  `CompletionProvider::asks_again` has the menu ask again after one while it
  holds Emmet's item, with `editor.completion.auto_trigger` off too. Where the
  abbreviation so far expands to nothing (`li[` before its `]`) and nothing else
  is offered, the menu closes; quick suggestions or `ctrl-space` bring it back.
- The documentation is fenced, so the menu's markdown renderer shows HTML as
  text.
- A bare word in the menu comes before the open buffers' words.
  `emmet_tab::the_completion_menu_s_item_wins_over_expanding` now turns
  `emmet.completions` off to keep its `division` first.
- The tests configure the fake as an HTML server; `LspHover::server` stands in
  for hovers only.
- T2445 F1: fixed with `EditorView::insert_snippet`, which splits vim's insert
  session.

**Follow-ups**

- The same editor lookup is still copied at
  `crates/fe-workbench/src/sql_completion.rs:99` and
  `crates/fe-workbench/src/ignore_assist.rs:248` (with its check at `:555`).
- `crates/fe-workbench/src/snippet_picker.rs:232` still inserts through
  `model_mut().insert_snippet`, so Insert Snippet has T2445 F1's flaw; it could
  use `EditorView::insert_snippet`.
- `emmet.completions` and `emmet.tab` still say "Not in effect yet" in
  `crates/fe-config/src/settings.rs:946` and `:950`, and so in
  `docs/user/src/reference/settings.md`.
