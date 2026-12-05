---
task_uid: "01m8t9g2e1502qzpv7m4enec0j"
task: "T2267"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-config/tests/kohiki_theme.rs passes: ground L* 92-96 and not white; ink 10-15:1 on the editor; ink, muted and faint \u003e= 4.5:1 on all 8 surfaces; every [syntax] capture and the foreground opaque and \u003e= 4.5:1 on editor.background and editor.active_line (\u003e20 captures); success/error, warning/error, accent/agent \u003e= 0.05 apart in OKLab L; jump labels 7:1/4.5:1/3:1; colour-blind blue and orange \u003e= 4.5:1 on every surface and their soft grounds, \u003e= 0.05 apart; terminal ansi 1-6 and 9-14 \u003e= 4.5:1"
    required: true
    manual: false
  - id: "C2"
    text: "Kohiki is in the picker and settings: theme_picker::theme_picker_tests::choosing_a_bundled_theme_applies_and_keeps_it lists row(\"Kohiki\", Light) right after Hakuji; setup_wizard_model_tests::steps_in_order lists Kohiki among the light themes; settings_editor::choices_tests::theme_dropdown_lists_installed_and_bundled passes; kohiki_theme.rs loads [theme] name = \"Kohiki\" and light = \"builtin/kohiki\" with no diagnostics"
    required: true
    manual: false
  - id: "C3"
    text: "kohiki.toml sets every [editor] and [syntax] key hakuji.toml sets (checked in kohiki_theme.rs); hakuji.toml is unchanged from the base, DEFAULT_LIGHT is still \"hakuji\" and find(\"light\") is still Hakuji"
    required: true
    manual: false
  - id: "C4"
    text: "Increase Contrast and colour-blind hold: theme::tests::high_contrast_tokens_hold_for_every_shipped_theme, theme::tests::high_contrast_editor_palette_for_every_shipped_theme (fe-config) and every test in color_blind.rs pass with Kohiki bundled"
    required: true
    manual: false
  - id: "C5"
    text: "Golden (manual): crates/fe-workbench/examples/screenshots/golden/kohiki_workbench.png shows the project tree in the sidebar and a Rust file in the editor (cursor line, selection, comment) in Kohiki, and cargo run -p fe-workbench --example screenshots matches every golden"
    required: true
    manual: false
  - id: "C6"
    text: "No existing golden changes (manual): git diff --name-only \u003cbase\u003e -- '**/golden/**' lists only kohiki_workbench.png and setup_wizard_light.png (the wizard's Light grid gains a Kohiki tile beside Hakuji; nothing else in it moves), so every other Hakuji golden is byte-identical, and cargo run -p fe-gpui --example screenshots still matches"
    required: true
    manual: false
  - id: "C7"
    text: "The pinned bundled-theme lists are updated and the workspace tests pass: minimap_theme_keys (14), sticky_scroll_colors, terminal_ansi_theme (Kohiki has its own [terminal] table), vim_yank_highlight_colors, license_files (FIRST_PARTY), template_theme_names, bundled_themes, jump_label_contrast, vim_mode_colors, quick_scope_colors, syntax_styles"
    required: true
    manual: false
---

# Kohiki: a warm-paper light theme (#f4efe6 ground, #2b2620 ink) beside Hakuji, softer than its white

# Kohiki: a warm-paper light theme, softer than Hakuji's white

User request: "Can we create a version of the light theme that's less jarring on
the eyes than a white background?" The user chose the warm paper direction
(mockup: https://claude.ai/artifact/4SaNcgS5oaQuHSSzY7rrsx).

Bundle a new first-party light theme, **Kohiki** (id `kohiki`). It sits beside
Hakuji and is selectable but is not the default. **Hakuji is unchanged**: no
edit to `hakuji.toml`, `DEFAULT_LIGHT` stays `"hakuji"`, and no Hakuji or other
existing golden moves.

Name: kohiki (粉引, "powder-dusted") is white slip brushed over iron-bearing
clay. It gives a warm, soft off-white, never porcelain-bright, and belongs with
Tenmoku, Yohen and Hakuji. ("Shino" is already a syntax-role name in
design-system.md, so it isn't used.)

## How themes ship today (main)

- Theme files: `crates/fe-config/themes/*.toml` (kiln theme format, plus
  Tenmoku's tables `[editor]`, `[syntax]`, `[syntax_style]`, `[terminal]`,
  `[file_icon]`, `[agent]` and `[color_blind.*]`).
- Registry: `crates/fe-config/src/themes.rs`, the `BUNDLED` table (title, id,
  appearance, `include_str!`). The theme picker (`fe-workbench/src/theme_picker.rs`),
  the Settings editor's theme dropdowns, the setup wizard's light list
  (`setup_wizard_model.rs::theme_options`), `[theme] name` lookup (`themes::find`)
  and `builtin/<id>` slots all read this table. Nothing else needs registering.
- Theme titles are plain literals and aren't localised. The settings cards'
  `workbench-settings-theme-hakuji` is only for the Yohen/Hakuji/System cards,
  and Kohiki gets no card.
- Increase Contrast: `fe-config/src/theme.rs` tests
  `high_contrast_tokens_hold_for_every_shipped_theme` and
  `high_contrast_editor_palette_for_every_shipped_theme` iterate
  `bundled_themes()`, so they cover Kohiki automatically. They must pass
  unchanged.
- Other tests already iterate every bundled theme, and Kohiki must pass them
  unchanged: `jump_label_contrast`, `vim_mode_colors`, `quick_scope_colors`
  (≥3:1 on the editor), `syntax_styles`, `bracket_pair_colors_default`,
  `template_theme_names`, `bundled_themes`, the fe-workbench
  `settings_editor` `choices_tests::theme_dropdown_lists_installed_and_bundled`,
  and `plugin_panel_realtime_tests`.

## Kohiki's values

Start from `hakuji.toml` copied whole, so every key and every `[syntax]`
capture Hakuji sets is set (unset captures would inherit Hakuji's
white-tuned colours). Then apply the values below. They are the user's chosen
starting point, and the worker may tune them only within the floors under
"Contrast floors".

Surfaces:
- `editor.background` / `surface.background` / `minimap_background` /
  `sticky_scroll_background`: `#f4efe6` (CIE L* 94.6)
- `surface.panel` `#ebe5da`, `surface.chrome` and `tab.inactive` `#e4ddd0`
- `surface.raised` and `popover_background`: `#f4efe6`
- `border.default`, `list.indent_guide`, `ruler`, `popover_border` and
  `sticky_scroll_shadow`: `#d6cdbd`
- `editor.active_line` and `debug_frame_line`: `#ece6db`
- `state.selected` and `minimap_selection` (focused selection row): `#efd9c6`
- `editor.selection` `#9a431333`
- Derived here and tunable: `state.hover` / `sticky_scroll_hover` /
  `fold_hover` `#e5dfd3`, `state.selected_inactive` / `state.pressed`
  `#e1dacd`, `border.control` `#bfb5a4`

Text:
- `text.primary`, `editor.foreground` and `tab.active_text`: `#2b2620` (not pure
  black: 13.1:1 on the editor)
- `text.muted` `#4d463c`, `text.faint` and `gutter_foreground` `#5c554b`
- Accent, cursor and focus ring (`accent.base`, `state.focus_ring`,
  `editor.cursor`, `vim_mode_normal`, `debug_frame_arrow`): `#9a4313`

Syntax (Hakuji's hues, one step deeper):

| Role | Captures (as Hakuji maps them) | Kohiki |
| --- | --- | --- |
| keyword (jun) | keyword, punctuation.special, variable.builtin, markup.list, comment.perf | `#6f3096` |
| string (oribe) | string, markup.quote, markup.raw | `#2a641b` |
| function (ame) | function, markup.heading | `#7f4f00` |
| type / tag (seiji) | type, tag, constructor, module, string.special, markup.link.url | `#0a625a` |
| property / attribute (lapis) | property, attribute, function.macro, label, markup.link, string.special.key | `#214db0` |
| number / constant (peach bloom) | constant, number, escape, string.placeholder | `#952a60` |
| comment | comment, markup.strikethrough | `#635c52` (italic, as in Hakuji) |
| operator / punctuation | operator, punctuation | `#544e45` |

Every other Hakuji role is re-derived for the new ground under the same floors.
That covers status signals and their `*_soft` grounds, `diff_*_row` and
`diff_*_word` (keep the 65% changed-word comment rule from
docs/decisions/0xqbkrz0yh-default-themes.md), `find_match*`,
`identifier_highlight`, the `debug_*`, `coverage_*` and `minimap_*` keys,
`agent.*`, `[file_icon]`, jump labels, the vim mode colours, `[terminal]`
ANSI (give Kohiki its own `[terminal]` table held to 4.5:1 on `#f4efe6`, so
it doesn't inherit Hakuji's) and `[color_blind.*]` (Okabe-Ito blue and
vermillion moved in OKLab L, as Hakuji's are). Write the header comment and
per-section comments in hakuji.toml's style, saying where each value comes
from.

## Contrast floors (what the new test enforces)

WCAG 2 contrast from relative luminance; OKLab for lightness:
1. Ground: `editor.background` CIE L* between 92 and 96, not `#ffffff`; panel
   and chrome no lighter than the editor.
2. `text.primary` between 10:1 and 15:1 on the editor (soft, not pure black).
3. Every text step (primary, muted, faint) ≥ 4.5:1 on each of chrome, panel,
   editor, active line, hover, selected_inactive, selected and raised (the
   SURFACES list of yohen_hakuji_contrast.rs). `editor.foreground` ==
   `text.primary`.
4. Every code colour (each `[syntax]` capture plus the foreground) is opaque and
   ≥ 4.5:1 on `editor.background` and `editor.active_line`. More than 20
   captures are checked.
5. Paired signals differ by ≥ 0.05 in OKLab L: success/error, warning/error,
   accent/agent.
6. Jump labels: glyph ≥ 7:1 on the live label and ≥ 4.5:1 on the preview, and
   both boxes ≥ 3:1 on the editor.
7. Colour-blind mode: the blue and orange replacements each ≥ 4.5:1 on every
   surface and on their own soft ground, and ≥ 0.05 apart in OKLab L.
8. `[terminal]` ansi_1–6 and ansi_9–14 ≥ 4.5:1 on the editor background.

(Measured from the starting values: the text and syntax colours are 5.75–13.1:1
on the editor and ≥5.31:1 on the active line. The lowest are comment and accent,
at 5.26:1 on panel, 4.89/4.88:1 on chrome and 4.84:1 on the focused selection
row. All are above 4.5.)

## Files that pin the bundled list (update them in place)

Append Kohiki after Hakuji in `BUNDLED`, so every existing row keeps its
position:
- `crates/fe-config/tests/color_blind.rs`: `a_theme_without_the_table_is_unchanged`
  skips `["yohen", "hakuji"]`, so add `"kohiki"`.
- `crates/fe-config/tests/minimap_theme_keys.rs`: `bundled_themes().len()` 13 → 14.
- `crates/fe-config/tests/sticky_scroll_colors.rs`: the `want` array (13 → 14), with
  Kohiki's `[background, 0, shadow, hover]`.
- `crates/fe-config/tests/terminal_ansi_theme.rs`: skip `kohiki` with Yohen/Hakuji
  (own table), and `len() - 4` → `len() - 5`.
- `crates/fe-config/tests/vim_yank_highlight_colors.rs`: add the `include_str!`.
- `crates/fastedit/tests/license_files.rs`: add `kohiki.toml` to `FIRST_PARTY`.
- `crates/fe-workbench/src/theme_picker_tests.rs`: the full row list gets
  `row("Kohiki", Appearance::Light, false)` after Hakuji.
- `crates/fe-workbench/src/setup_wizard_model_tests.rs::steps_in_order`: the light
  labels gain "Kohiki" after "Hakuji".
- `crates/fe-config/settings-template.toml`: the `theme.name` comment lists every
  bundled title (`template_theme_names` checks it). Add Kohiki, then regenerate
  `crates/fe-config/l10n/en-US/settings-template.ftl` with the crate's generator.
- `README.md` line ~98: add Kohiki to the Themes bullet.

`design_role_tokens.rs` and `quick_scope_colors.rs` need no edit (they read the
directory and check only the snapshot's themes).

## New tests (new files)

- `crates/fe-config/tests/kohiki_theme.rs`: floors 1–8 above (copy the WCAG and
  OKLab helpers, as yohen_hakuji_contrast.rs does). Also check that `find("Kohiki")`
  and `find("kohiki")` give a Light theme whose file parses with no
  diagnostics, and that `EditorPalette::for_theme` gives no warnings. Check
  that it sets every `[syntax]` key hakuji.toml sets and every `[editor]` key
  hakuji.toml sets. Check that a user file `[theme]\nmode = "light"\nname =
  "Kohiki"` and `light = "builtin/kohiki"` load cleanly. Check that
  `DEFAULT_LIGHT` is still `"hakuji"` and that `find("light")` is still
  Hakuji.
- Screenshot: a new `crates/fe-workbench/examples/screenshots/kohiki_scene.rs` (modelled
  on `markdown_scene.rs`/`icons_scene.rs`). It shows the workbench with the
  project tree expanded in the sidebar and a Rust file open in the editor, with
  a cursor line, a selection and a comment, under `[theme] mode = "light"`
  `light = "builtin/kohiki"`. Its golden is
  `crates/fe-workbench/examples/screenshots/golden/kohiki_workbench.png`. Declare
  it in `examples/screenshots/main.rs` (one `mod` line under
  `cfg(target_os = "macos")`) and chain `kohiki_scene::check` in `scenes.rs`
  after `icons_scene`.

## Out of scope

Settings theme cards (Yohen/Hakuji/System), design-system.md tables, making
Kohiki a default, and any change to Hakuji or other themes.

Cross-card note: T2206 (Rainbow variables, ready, waiting on T2200/T2203)
requires every bundled theme to define `variable.rainbow.1..5`, and its scope
lists the theme files by name. If this card lands first, T2206 needs
`kohiki.toml` added to its scope. If T2206 lands first, Kohiki copies those
keys from hakuji.toml (C3 below checks this).

## Implementation notes

- Values: the spec's ground, surfaces, text, accent and syntax as given. The
  other roles were derived from Hakuji's with a WCAG/OKLab script. Signals
  moved in OKLab L alone (chroma reduced only where sRGB runs out) until they
  have the contrast on `#f4efe6` that Hakuji's have on white. Shinsha
  (`#910004`) and oil spot (`#305476`) go further, so success/error and
  accent/agent stay at least 0.05 apart in L. The soft grounds sit 0.051 under
  the ground in L, as Hakuji's sit under white, with celadon-soft's chroma
  share. Each diff word's alpha is the highest that keeps the 65% comment rule.
  Disabled breakpoint and bright black use the faint text's hue, at the
  contrast Hakuji's greys have on white. The colour-blind blue and orange are
  Hakuji's, moved the same way as the signals.
- Tests: `kohiki_theme.rs` copies the WCAG/OKLab helpers, as
  yohen_hakuji_contrast.rs does, and adds the diff-word rule from
  `fe-gpui diff_view_words_tests`. That test only checks the default
  palettes. `color_blind.rs` now runs every check on all three themes with
  the table (`CARRYING`), not just the skip list.
- Screenshot: `kohiki_scene.rs` reuses `scenes::write_project`,
  `use_settings` and `capture_with`. The cursor-line band draws only on rows
  with an empty selection (`fe-display` layout `active_rows`), so the scene
  sets two selections: a selection on line 7 and a caret on line 11. It runs
  last in the chain.
- Rev 2 scope additions: `coverage_colors.rs` and `debug_tints.rs` have their
  own theme lists, `embedded_background_token.rs` pinned the count (13), and
  `setup_wizard_light.png` gains the Kohiki tile.
