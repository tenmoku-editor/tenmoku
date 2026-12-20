---
task_uid: "01ma5473f0vggz9kjy6kba1f1p"
task: "T2582"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-config test quiet_rainbow passes: Yohen's five rainbow colours are #e6a189 #c6b470 #8ac596 #6bc3d8 #e19dbc, Hakuji's #79371e #5e4b00 #195c2e #00596f #743355, and keyword, keyword.return, keyword.function and keyword.control are bold in both themes and not bold in Tenmoku Dark"
    required: true
    manual: false
  - id: "C2"
    text: "fe-config test rainbow_palette passes with Yohen and Hakuji held to pairwise OKLab dE \u003e= 5 and chroma below their keyword colour, and the other twelve bundled themes held to the unchanged dE 10 and 6 rules and the unchanged contrast floors"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui test bold_keywords passes: in Yohen, fn and return in a Rust line draw bold in the keyword colour, and each character after them sits at its column times the regular advance"
    required: true
    manual: false
  - id: "C4"
    text: "docs/design/design-system.md's Syntax section and both theme files' comments say rainbow variables are quieter than keywords on purpose, and docs/design-language.md lists keyword = \"bold\" for Yohen and Hakuji"
    required: true
    manual: false
  - id: "C5"
    text: "the fe-gpui, fe-workbench, fe-markdown-view and fe-chat-view screenshot examples pass, with the regenerated goldens listed in Implementation notes"
    required: true
    manual: false
---

# Quieter rainbow variables and bold keywords in Yohen and Hakuji: soft-tint rainbow colours below the keyword's chroma, keyword bold (TEN-5)

## Why

Linear TEN-5 (https://linear.app/darylrobbins/issue/TEN-5/quieter-rainbow-variables-and-bold-keywords-in-yohen-and-hakuji).
USER-approved 12-18: with `editor.rainbow_variables` on, every variable is as bright and saturated as
the keywords, so keywords are hard to spot. The USER chose quieter "stronger tints" for the five
rainbow colours, plus bold keywords, in Yohen and Hakuji only. (Rev 2: the first pick, softer
tints, made the five too hard to tell apart.)

## Change

1. `crates/fe-config/themes/yohen.toml` `[syntax]`:
   `variable.rainbow.1` `#e6a189`, `.2` `#c6b470`, `.3` `#8ac596`, `.4` `#6bc3d8`, `.5` `#e19dbc`.
2. `crates/fe-config/themes/hakuji.toml` `[syntax]`:
   `variable.rainbow.1` `#79371e`, `.2` `#5e4b00`, `.3` `#195c2e`, `.4` `#00596f`, `.5` `#743355`.
   The palette: OKLCH hues 40/95/150/215/350; Yohen L 0.77 C 0.09, Hakuji L 0.42 C 0.10. Hakuji's
   tints sit at the edge of sRGB: use the hex values as written, don't recompute them.
   Measured: least pairwise OKLab dE x100 is 7.5 in Yohen and 8.2 in Hakuji. Chroma: Yohen 0.091
   against its keyword's 0.098, Hakuji about 0.10 against 0.178.
3. Both themes, `[syntax_style]`: `"keyword" = "bold"`. By the longest-prefix rule
   (`EditorPalette::style_for`, `EditorTheme::syntax_styles`) this covers every `keyword.*` capture
   that has no style of its own. Check that no longer `keyword.*` entry in either table overrides it
   (T2575/T2576 edit these tables first).
4. Relax `crates/fe-config/tests/rainbow_palette.rs` for Yohen and Hakuji only:
   - the five need pairwise OKLab ΔE ≥ 5 (not 10);
   - each has lower OKLCH chroma than the theme's `keyword` colour;
   - the ΔE ≥ 6 floor from keyword/string/type/function can fail in Yohen (the soft tints were about 4.2): for these two
     themes the chroma rule replaces it.
   The other twelve bundled themes keep today's rules unchanged. The contrast test stays as it is:
   every new colour is at least 7.8:1 (Yohen) and 7.4:1 (Hakuji) on the cursor line.
5. Comments in both theme files, above the rainbow block and on the `keyword` style, and the docs say
   variables are quieter than keywords on purpose:
   - `docs/design/design-system.md` `### Syntax`: Keyword's Style column says Bold; add the rainbow
     tints, a row or a note under the table, with the reason.
   - `docs/design-language.md`: the sentence "Yohen and Hakuji also set `comment = "italic"` and
     `"function.definition" = "bold"`" gains `keyword = "bold"`.
6. Bold keeps the grid. The code font's bold face must have the regular face's advance width, so a
   bold keyword doesn't shift the text after it. Pin this in a new fe-gpui test
   (`crates/fe-gpui/tests/bold_keywords.rs`, modelled on `crates/fe-gpui/tests/definition_bold.rs`).
   In Yohen, a line like `fn main() { return 1; }` has `fn` and `return` spans bold, keeping
   their colour. Each character after a bold keyword sits at its column times the regular advance.
7. Screenshot goldens drawn in Yohen or Hakuji with code in view change because the keywords are bold.
   Regenerate only the goldens that change. List them in Implementation notes and check by eye that
   only keyword weight moved.

Other bundled themes are unchanged.

## Tests

- New `crates/fe-config/tests/quiet_rainbow.rs` pins the ten values and checks `keyword`,
  `keyword.return`, `keyword.function` and `keyword.control` style bold in Yohen and Hakuji, and not
  bold in Tenmoku Dark.
- `rainbow_palette.rs` as relaxed above.
- `bold_keywords.rs` as in step 6.

## Implementation notes

- Neither theme's `[syntax_style]` had a longer `keyword.*` entry, so `"keyword" = "bold"` covers
  every keyword capture by prefix.
- `rainbow_palette.rs`: a `quiet(id)` switch (Yohen, Hakuji) lowers the pairwise floor to
  `QUIET_APART` (5) and swaps the ΔE ≥ 6 rule against keyword/string/type/function for "OKLCH
  chroma below the keyword's". The other twelve themes and the contrast test are unchanged.
- `bold_keywords.rs` reuses `tests/support/core_text.rs` (`with_app`, CoreText on macOS) and
  `EditorView::drawn_glyph_xs` / `drawn_font_id`, as `cursive_faces.rs` does. It compares Yohen
  with and without its style table, so "keeps its colour" doesn't hard-code a colour conversion.
- Regenerated goldens (each diff checked by eye: only keyword glyphs moved, to bold):
  - fe-gpui: annotated_gutter, highlighted_rust, large_c, long_line, markdown_fence, minimap,
    minimap_characters, minimap_left, minimap_marks, multi_cursor, multi_line_selection,
    sticky_scroll, tabs, three_digit_gutter, which_key_icons, which_key_popup.
  - fe-workbench: plugin_panel_dark, plugin_panel_grid_dark, plugin_panel_grid_light,
    plugin_panel_light, remote_connect_error, restricted_mode_dark, restricted_mode_light,
    setup_wizard_dark, setup_wizard_light, workbench.
  - long_line, markdown_fence, remote_connect_error, restricted_mode_*, setup_wizard_* and
    workbench were still under the 0.1% tolerance, but they changed (835 to 2254 pixels, keywords
    only), so they were regenerated too.
  - fe-markdown-view and fe-chat-view: none changed; both examples pass.
- `crates/fe-config/tests/syntax_styles.rs` (added to scope in the respec): the bundled palettes'
  style count is `markup().len() + 8` with the new `keyword` entry, which the test now checks is
  bold; renamed `..._and_bold_function_definitions_and_keywords`.
- `design-system.md` lists the ten tints in the note under the Syntax table, not as a table row:
  `crates/fe-config/tests/yohen_hakuji_values.rs` holds the table's rows to the design's roles.
