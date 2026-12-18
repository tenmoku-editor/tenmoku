---
task_uid: "01ma3r8m11b0b80ayygkeehkf1"
task: "T2570"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-config tests cursive_style pass: cursive_parses_and_combines, union_keeps_cursive, a_theme_styles_a_capture_cursive, an_unknown_word_names_cursive"
    required: true
    manual: false
  - id: "C2"
    text: "fe-config tests cursive_font_settings pass (cursive_font_is_unset_by_default, cursive_font_settings_parse, the_template_documents_them), and template_is_all_defaults passes"
    required: true
    manual: false
  - id: "C3"
    text: "tests::settings::schema_matches_golden and tests::l10n::template_ftl_matches_golden pass with UPDATE_GOLDEN unset; fastedit reference_pages_are_up_to_date and generated_pages_cover_every_setting_key pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-gpui definition_bold, styled_spans and syntax_styles tests pass with only cursive: false added to their FontStyle literals"
    required: true
    manual: false
---

# Add the cursive font style word to themes' [syntax_style], and the editor.cursive_font_family and editor.cursive_font_features settings, with the italic fallback documented

## Problem

USER-approved feature (12-18): **cursive as its own font style, separate from italic.** Comments stay
italic (Spline Sans Mono's italic face). A theme can mark other captures `cursive`, drawn in a script
italic the user picks: Victor Mono, Operator Mono, Cascadia Code with `ss01`, or MonoLisa with `ss02`.
No font is bundled.

Today a theme's `[syntax_style]` knows only `italic`, `bold`, `strikethrough` and `normal`
(`crates/fe-config/src/theme.rs`: `FontStyle` ~:367, `FromStr` ~:437), and nothing names a second
font family. This card covers the config half only: the style word, the two settings and the documented
fallback. Drawing them is the next card (fe-gpui). Which captures each bundled theme marks cursive is a
separate later decision. Change no theme files.

## Change

**The `cursive` style word** (`crates/fe-config/src/theme.rs`)
- `FontStyle` gains `pub cursive: bool`, plus a `FontStyle::CURSIVE` const beside `ITALIC`/`BOLD`.
- `FromStr` accepts `cursive`, which combines with the other words: `"bold cursive"` is cursive and bold.
- `union` ORs `cursive` too, so the doc-emphasis rule (`DOC_EMPHASIS`) carries it like the others.
- Doc comment on `FontStyle` and its `cursive` field: "drawn in `editor.cursive_font_family` with
  `editor.cursive_font_features`, scaled to the editor font's advance; drawn as italic when that family
  is unset or not installed."
- `config-theme-not-font-style` in `crates/fe-config/l10n/en-US/config.ftl` lists the words as
  `italic, cursive, bold, strikethrough`.
- Adding the field breaks struct literals of `FontStyle` in other crates' tests. Add `cursive: false` at
  each one and change nothing else: `crates/fe-config/tests/syntax_styles.rs`,
  `crates/fe-gpui/tests/definition_bold.rs`, `crates/fe-gpui/tests/styled_spans.rs` (~:368) and
  `crates/fe-gpui/tests/syntax_styles.rs`. `rg -n "FontStyle \{" crates` should list nothing else outside
  theme.rs. Leave fe-gpui's src alone: `SpanStyle::new` reads fields and doesn't build the struct.

**Settings** (`crates/fe-config/src/settings.rs`, `EditorSettings`, beside `font_family` /
`font_ligatures` ~:1342-1480 and its `Default` ~:1858)
- `cursive_font_family: Option<String>`. Model it on `font_family`:
  `#[serde(skip_serializing_if = "Option::is_none")]` and `#[schemars(length(min = 1))]`. Doc: "The
  family that captures a theme styles `cursive` are drawn in, such as "Victor Mono", "Operator Mono",
  "Cascadia Code" (with `ss01`) or "MonoLisa" (with `ss02`). Its italic face is scaled so its advance
  matches the editor font's. Unset, or not installed, `cursive` draws as italic."
- `cursive_font_features: Vec<String>`, defaulting to empty. These are OpenType feature tags turned on in
  the cursive font, such as `["ss01"]`. Each item is four characters
  (`#[schemars(inner(length(min = 4, max = 4)))]` or the nearest form schemars accepts). Doc says the
  tags apply only to the cursive font.
- Follow the file list of the closest precedent, 5451d0e4d (T2204, `editor.shade_embedded`):
  `crates/fe-config/settings-template.toml` gets `# cursive_font_family = "Victor Mono"` and
  `# cursive_font_features = []` with comments, after `font_ligatures`. Then:
  - `crates/fe-config/l10n/en-US/settings.ftl` gets `settings-editor-cursive_font_family` and `…_features`.
  - `crates/fe-config/l10n/en-US/settings-template.ftl` and the qps-ploc fixture
    `crates/fe-config/src/tests/fixtures/qps-ploc/settings-template.ftl` get the template keys.
  - `crates/fe-workbench/l10n/en-US/settings.ftl` gets labels "Cursive Font" and "Cursive Font Features".
  - `crates/fe-config/settings.schema.json` is regenerated with `UPDATE_GOLDEN=1`.
  - `docs/user/src/reference/settings.md` is regenerated with
    `cargo run -p fastedit --example gen_user_docs`.
- `crates/fe-config/tests/template.rs` `template_is_all_defaults`: add `cursive_font_family` to the
  editor's unset list, as `font_family` is.

**Tests** (new files)
- `crates/fe-config/tests/cursive_style.rs` has four tests:
  - `cursive_parses_and_combines`: `"cursive"` and `"bold cursive"` parse.
  - `union_keeps_cursive`.
  - `a_theme_styles_a_capture_cursive`: a theme TOML with `[syntax_style] keyword = "cursive"` resolves
    `keyword`'s style in `EditorPalette::styles` to cursive.
  - `an_unknown_word_names_cursive`: the error for `"squiggly"` mentions `cursive`.
- `crates/fe-config/tests/cursive_font_settings.rs` has three tests:
  - `cursive_font_is_unset_by_default`: family `None`, features empty.
  - `cursive_font_settings_parse`: `[editor] cursive_font_family = "Victor Mono"` and
    `cursive_font_features = ["ss01"]` parse.
  - `the_template_documents_them`: `USER_SETTINGS_TEMPLATE` has both commented lines.

Precedent: 5451d0e4d (T2204) and 7ed9fcac4 (T1026, `font_ligatures`).

## Implementation notes

- Reused: `FontStyle`'s parser, union and theme overlay; `font_family`'s serde/schema form for
  `cursive_font_family`.
- Besides `cursive: false`, `crates/fe-config/tests/syntax_styles.rs` `a_bad_style_is_a_warning`
  now expects the new word list in the `config-theme-not-font-style` message.
