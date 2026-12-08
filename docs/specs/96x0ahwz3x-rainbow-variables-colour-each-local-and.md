---
task_uid: "01m98z6mw3pm9e7v96x0ahwz3x"
task: "T857"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-editor/tests/rainbow_hash.rs: the name hash is fixed (golden names to indices 1..5), same name same index, and spreads a sample of 50 identifiers over all five"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-config/tests/rainbow_palette.rs: every bundled theme defines variable.rainbow.1..5, pairwise distinct and distinct from its keyword, string, type and function colours, each passing the contrast floors on the editor background, also under Increase Contrast"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-workbench/src/tests/rainbow_variables.rs: with the workbench flag on, an open .ts buffer's locals and parameters get Foreground variable.rainbow.N by name hash (same name same N, fields and constants undecorated); at its default (off) there are none; semantic-token variable/parameter tokens get them too and constants/properties do not; except the Known limits F3 (windowed highlights all count as complete) and F5 (highlights finishing after the retry budget aren't rescanned), follow-up T874"
    required: true
    manual: false
  - id: "C4"
    text: "A SyntaxUnderline over a rainbow variable is drawn in the rainbow colour (T2200 interaction)"
    required: true
    manual: false
---

# Rainbow variables: colour each local and parameter by a hash of its name, off by default (Mac T2206)

# Rainbow variables (semantic highlighting)

Off by default: gate every mark through one function `rainbow_variables_enabled(&Workbench) -> bool` reading a plain workbench field that defaults to false (tests set it directly). The `editor.rainbow_variables` setting that flips it is a separate card that depends on this one. When on, each local variable and parameter is drawn in one of five theme colours chosen by a stable hash of its name, as JetBrains' "semantic highlighting" does: the same name is the same colour everywhere in a file and across sessions and machines (use a fixed hash such as FNV-1a over the name's UTF-8 bytes, modulo 5; never `DefaultHasher`/`RandomState`). Same-named different variables sharing a colour is accepted, as in JetBrains. Fields, properties, constants, functions and everything else keep their normal colours.

## Where names come from
- LSP semantic tokens, where a server sends them: crates/fe-workbench/src/lsp_semantic_tokens.rs already maps tokens to "variable" and "variable.parameter" (`highlight_name`); in `decorations()` push an extra `DecorationKind::Foreground("variable.rainbow.N")` for those two names (not "constant", not "property") over the token range, after the normal Foreground so it wins. Name text comes from the buffer snapshot.
- Otherwise tree-sitter: the highlight spans named `variable` and `variable.parameter` (crates/fe-syntax/src/highlight.rs `Highlight`, `Syntax::highlights` in syntax.rs). Compute the rainbow decorations in the workbench from those spans, as a new module crates/fe-workbench/src/rainbow_variables.rs, for buffers with no semantic-token answer. Where a buffer has semantic tokens, the LSP path wins; do not double-decorate.
- Hash helper and the `variable.rainbow.1`..`.5` name constants live in crates/fe-editor/src/decorations.rs or the new module (implementer's choice; keep the hash pure and unit-tested).

## Theme
Five colours per bundled theme, keys `"variable.rainbow.1"`..`"variable.rainbow.5"` in each theme's `[syntax]` table (crates/fe-config/themes/*.toml, all 13: catppuccin-frappe, -latte, -macchiato, -mocha, hakuji, tenmoku-dark, -ember, -light, vscode-2026-dark, -light, vscode-dark-modern, vscode-monokai, yohen). Within a theme the five are pairwise distinct (perceptibly: not just different hex) and distinct from that theme's keyword, string, type and function colours; each passes the contrast floors on the editor background, including Increase Contrast (see the existing floors in crates/fe-config/tests/editor_palette.rs and crates/fe-config/tests/yohen_hakuji_contrast.rs; Increase Contrast adjusts via the code in crates/fe-config/src/theme.rs / fastedit/src/theme.rs, so check it lifts these keys too). Calm, not neon.

These keys are decoration-only names, not new `Highlight` vocabulary entries, so they need no `NAMES` change; confirm the bundled-theme tests (editor_palette.rs UNCOLOURED, semantic_theme_keys.rs, bundled_themes.rs, design_role_tokens.rs) do not require them to be listed, and add them where one does.

## Interaction
T2200 (reassigned underline) draws `SyntaxUnderline` in the token's colour; the underline must follow the rainbow colour on a rainbow variable. If its colour lookup takes the base highlight name, pass the rainbow name there instead. No file overlap is expected beyond decorations.rs (T2203 also edits it: rebase).

## Out of scope
Fields/properties/constants; per-scope hash seeds; user-configurable palette size; a toggle command (the setting is live).

## Known limits

- Review 36hznb F3 (medium): a windowed tree makes all highlight results count as complete; telling window-only incompleteness apart needs a settled flag in crates/fe-syntax/src/syntax.rs. Follow-up T874.
- Review 36hznb F5 (medium): after the retry budget, highlights that finish later without a parse-state change are not rescanned; needs an EditorView::highlight_epoch accessor in crates/fe-gpui/src/view.rs. Follow-up T874.

## Implementation notes

- **Vocabulary, contrary to the spec.** The rainbow names had to join
  `NAMES` in crates/fe-syntax/src/highlight.rs: the painter resolves a
  `Foreground`'s or `SyntaxUnderline`'s name through
  `Highlight::from_capture` and the theme's per-`Highlight` table, so a name
  outside the vocabulary falls back to `variable` and the rainbow colour is
  never drawn. A theme without the keys draws all five in `variable`'s
  colour (longest-prefix resolution). editor_palette.rs needed no change:
  the bundled themes it checks now set the five, which `Highlight::all()`
  now lists. Scope widened by respec for highlight.rs, workbench.rs (the
  flag), reassigned_underline.rs (C4) and the fe-gpui underline colour test.
- **Hash.** `fe_editor::decorations::{fnv1a, rainbow_index,
  rainbow_variable, RAINBOW_VARIABLES}`: FNV-1a 32 over UTF-8, `% 5 + 1`.
- **Flag.** `Workbench::rainbow_variables` (default false), read only by
  `rainbow_variables::rainbow_variables_enabled`. The setting card should set
  it on reload and `cx.notify()` the workbench: the tree-sitter marks and the
  reassigned underlines follow at once (each records the flag in what it was
  found for), and the semantic-token path recolours the decorations it
  shows where they now lie (`recoloured`, which `decorations()` colours
  through too), at once and without asking its server, each named by the
  text it now covers: an answer that never comes or fails, before or after
  an edit, can't leave the old colours (review F2, rounds 1 and 2). Each
  edit while the flag is on does the same (review bn1yp6 F6), so a name
  edited takes its new name's colour before, or without, the answer for it:
  a scan of the buffer's token decorations that hashes each variable's text
  from the rope's chunks (`rainbow_variable_in`, no copy) and sets them again
  only if a colour changed.
- **LSP path.** `decorations()` pushes `Foreground(variable.rainbow.N)`
  after the token's own colour for `variable`/`variable.parameter` names
  (constants and properties excluded, kotlin-lsp's `val` handling kept), and
  renames that token's `SyntaxUnderline` (`mutable`/`modification`) to the
  rainbow name. `Workbench::shows_semantic_tokens(buffer)` says when an
  answer is shown; the tree-sitter path clears itself for such buffers, so
  nothing is decorated twice.
- **Tree-sitter path.** crates/fe-workbench/src/rainbow_variables.rs, per
  editor, the `observe_new`/`observe_self` + per-editor slot shape of
  reassigned_underline.rs, scanning only the rows in view with
  `spell_squiggles::{REST, rows_to_check, language_of}` (reused, as
  todo_comments.rs does) and `Syntax::checked_highlights`, retrying while the
  parse is behind as todo_comments does. Unfinished highlights are shown as
  the editor draws them and looked at again (`outcome`). A file over its
  parse limit takes its window's highlights, which `checked_highlights`
  never calls complete, as all those rows will have (review F3). What the
  marks were found for includes where the parse stands (`parse_of`), so a
  parse or window landing after the retries ran out looks again (review F5).
  See Known limits for what's left of F3 and F5.
- **Underline (C4).** While the flag is on, reassigned_underline.rs names
  each underline `""`, no colour of its own, so the painter draws it in the
  colour its text is drawn in, run by run, as it does rust-analyzer's
  `mutable` `self`: the rainbow colour where the name has it, a server's
  colour where its tokens say otherwise (review F4), and no text is read to
  name it, so a search landing for an older version can't slice past an
  edit (review F1). The semantic `mutable` underline is named after the
  token's rainbow colour, decided by the same token. fe-gpui
  `a_rainbow_variables_underline_is_drawn_in_its_rainbow_colour` checks both
  namings are drawn in the rainbow colour.
- **Palette.** Five colours per bundled theme (all 14, Kohiki included),
  chosen in OKLCH at chroma ≤ 0.12 and near-even lightness: pairwise OKLab
  ΔE ≥ 10, ≥ 6 from keyword/string/type/function, ≥ 4.5:1 (Yohen 6:1) on the
  editor background and cursor line. Increase Contrast moves no syntax colour
  (only the gutter and the grounds under text), so the test checks the
  floors on the high-contrast palette's grounds too.
- **Copies to share later.** rainbow_palette.rs carries its own OKLab and
  linear-sRGB helpers, as yohen_hakuji_contrast.rs:93 and kohiki_theme.rs:83
  do; fe-config's tests have no shared support module to put them in. The
  semantic-token test in tests/rainbow_variables.rs builds its own fake
  server script, as tests/lsp_semantic_tokens.rs:28 does, since that module
  is private to tests/mod.rs (held by T805 when this was written).

### Known limits (review 36hznb, round 2, F3 and F5)

- **A window's unfinished highlights count as final (F3).** For a file over
  its parse limit, `Syntax::checked_highlights` reports `complete: false`
  for every window, so the marks can't tell "only a window" from "the query
  ran out of time" or "an injected language is missing"; those rows count
  as done with what was drawn. Telling them apart needs fe-syntax's
  crates/fe-syntax/src/syntax.rs (outside this card): `checked_highlights`
  setting a new `Highlights` field (struct in highlight.rs), say `settled`,
  true when `finished && complete && !skipped` from a window as from a full
  tree; rainbow_variables.rs `marks` would then use `settled` in place of
  `complete || windowed`.
- **Highlights finishing after the retries ran out don't look again (F5).**
  A parse or window landing does (`parse_of`), but a query that finishes
  with more time, or an injected language that compiles, changes nothing the
  workbench can see without an edit or scroll. The signal is fe-gpui's
  `EditorView::highlight_epoch`, `pub(crate)` in crates/fe-gpui/src/view.rs
  (outside this card): a `pub fn highlight_epoch(&self) -> u64` accessor,
  added to `Made` in rainbow_variables.rs, would have each such draw look
  again. With it, unfinished rows would stay unfinished instead of counting
  as done out of tries.

