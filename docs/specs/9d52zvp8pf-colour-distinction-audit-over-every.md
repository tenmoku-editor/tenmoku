---
task_uid: "01m8ce778pj1vyzs9d52zvp8pf"
task: "T2118"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-config test every_grammar_golden_tells_its_roles_apart reads every built-in and first-party grammar golden and passes for Yohen and Hakuji, printing each finding as \u003ctheme\u003e \u003cgolden\u003e:\u003crow\u003e \u003ccapture\u003e \"\u003ctext\u003e\" / \u003ccapture\u003e \"\u003ctext\u003e\" = \u003ccolour\u003e"
    required: true
    manual: false
  - id: "C2"
    text: "The role grouping and the allow-list live in one table each in the test; every allow-list entry has a reason or a follow-up card number"
    required: true
    manual: false
  - id: "C3"
    text: "The decision file records findings per theme before and after, and lists the Tenmoku Dark, Light and Ember findings"
    required: true
    manual: false
  - id: "C4"
    text: "Any theme colour change is in the docs/design/design-system.md Syntax table; any moved screenshot golden was regenerated and its diff looked at"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-config -p fe-syntax passes"
    required: true
    manual: false
---

# Colour-distinction audit over every grammar golden: neighbouring tokens of different roles must differ in Yohen and Hakuji

# Every language looks designed: a colour-distinction audit over every grammar golden

USER direction (11-26): Tenmoku's direct-user edge is that it looks designed. T2114 (HTML tags in the keyword
colour in Yohen, Hakuji and Ember) shows the palette was tuned on a few languages and others fell back to a
shared colour. This card turns that class of bug into a check, so it is found once and can't come back with a
new grammar or a theme edit.

## What exists

- Every grammar has a token golden: `crates/fe-syntax/tests/golden/<lang>.<ext>.golden` for built-ins, and
  `extensions/grammars/<lang>/test/sample.<ext>.golden` for first-party wasm grammars. One token per line:
  `<row>:<start>-<end> <capture> "<text>"`. No parsing or wasm build is needed to read them.
- Themes are `crates/fe-config/themes/*.toml`. The editor resolves a capture to a colour by its longest listed
  prefix (as `Theme::style_for` does for styles, `crates/fe-config/src/theme.rs`); find the colour resolver the
  editor really uses and call that, don't re-implement it.
- The intended roles are the Syntax table in `docs/design/design-system.md` (Yohen and Hakuji), where some roles
  share a glaze on purpose (Macro, attribute, Property and Key are all Lapis).

## The check

A fe-config integration test, `every_grammar_golden_tells_its_roles_apart`, that for each house theme
(Yohen and Hakuji fail the test; Tenmoku Dark, Light and Ember are reported) and each golden:

1. Resolves every token's capture to a colour.
2. Groups captures into roles by the design table (keyword, function, type, string, constant (number,
   boolean, constant), lapis (attribute, property, key, macro), variable, tag, comment, operator,
   punctuation). Put the grouping in one table in the test, with the design-system row it comes from.
3. Flags two **neighbouring** tokens (consecutive in the golden on the same row, whitespace between them only)
   whose roles differ but whose colours are equal, unless the pair is on an explicit allow-list. The list starts
   with the pairs the design means to share (punctuation.special with keyword: template delimiters wear the
   keyword glaze per T2114) and each entry says why.
4. Prints every finding as `<theme> <golden>:<row> <capture a> "<text a>" / <capture b> "<text b>" = #rrggbb`,
   so a failure reads as a to-do list.

## Then fix what it finds

- For real clashes in Yohen and Hakuji, change the theme colour (keeping the design system's glazes; a new
  glaze or role needs a row in the Syntax table) or, where the grammar captures the wrong thing, fix that
  grammar's highlights.scm and regenerate its golden.
- Anything left for later gets an allow-list entry naming a follow-up card. Record the counts per theme before
  and after in the decision file, and list the Tenmoku Dark, Light and Ember findings there too (ports such as
  Monokai and VS Code Dark Modern share colours by design upstream: skip them).
- Theme colour changes can move screenshot goldens (the workbench scenes are Yohen). Regenerate them on the
  Mac with UPDATE_SCREENSHOTS=1 and look at each diff.

Depends on T2114 (same theme files; it settles tag vs keyword).

## Implementation notes

- Reused, not re-implemented: the editor's colour resolution is
  `fe_syntax::Highlight::from_capture` then `fe_syntax::resolve_theme` over
  `EditorPalette::for_theme(..).syntax` (as `fe_gpui::EditorTheme::colored`
  builds its table, `crates/fe-gpui/src/theme.rs:61`), falling back to the
  editor's foreground; themes load through `fe_config::themes::find`, as
  `yohen_hakuji_values.rs` does. The golden format is the one
  `crates/fe-syntax/src/tests/golden.rs` writes (1-based rows, byte columns).
- `yohen_hakuji_values.rs`'s role table gained the new Operator row and the
  moved captures (`syntax.variable.builtin` under Variable,
  `syntax.string.special` under Key), so the design table and the themes stay
  pinned together.
- Decisions, counts before and after, and every Tenmoku finding:
  `docs/decisions/9d52zvp8pf-colour-distinction-audit.md`.
- Follow-up filed: T2461 (injected code in a fenced or raw block keeps the
  block's `markup.raw` over its gaps); its pair is in `ALLOWED`.
- Carried findings T2130 F1 (commonlisp) and T2147 F1 (wolfram) are untouched:
  this card didn't edit those files.
- Screenshots: `fe-workbench`, `fe-markdown-view` and `fe-chat-view` examples
  all match. Nine `fe-gpui` scenes moved and were regenerated with
  `UPDATE_SCREENSHOTS=1` (scope added at revision 3): `highlighted_rust`,
  `multi_line_selection`, `multi_cursor`, `annotated_gutter`, `minimap`,
  `sticky_scroll`, `minimap_marks`, `minimap_characters`, `minimap_left`.
  Each diff was looked at: every changed pixel is a Rust `self` token (now
  ink, was Jun) or its minimap mark. The other goldens the update rewrote
  within tolerance were restored.
- Revision 4: three underline tests assumed Yohen draws `self` apart from
  the foreground. They now overlay `variable.builtin = #e06c75` on the bundled
  dark palette: `crates/fe-gpui/src/element/syntax_underline_color_tests.rs`
  (`check`) and `self_apart` in
  `crates/fe-workbench/src/tests/lsp_semantic_mutable_underline.rs`, which the
  workbench test applies with the existing `EditorView::set_colors`. The
  overlay is written twice (one per crate, a few lines each); a shared home
  would be an `EditorPalette` setter in `crates/fe-config/src/theme.rs`,
  outside this card's scope.
