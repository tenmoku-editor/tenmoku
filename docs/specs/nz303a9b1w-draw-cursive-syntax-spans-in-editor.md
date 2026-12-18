---
task_uid: "01ma3r8wsdjcgsa0nz303a9b1w"
task: "T2571"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui tests cursive_faces pass: cursive_is_scaled_to_the_code_advance, a_cursive_span_keeps_the_grid, cursive_draws_italic_without_a_family, a_cursive_edge_inside_a_ligature_moves_to_its_end"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui tests cursive_font_tests::an_uninstalled_family_has_no_cursive_font, cursive_font_tests::cursive_features_reach_the_font and cursive_font_tests::changing_the_setting_changes_an_open_editor pass"
    required: true
    manual: false
  - id: "C3"
    text: "existing fe-gpui styled_spans, syntax_styles, markup_styles and font_ligatures_tests pass; the only edits to them are SpanStyle literals"
    required: true
    manual: false
  - id: "C4"
    text: "cargo run -p fe-gpui --example screenshots passes with every existing golden unchanged; cursive_spans matches its golden (Courier New as the cursive family), and prints skipped where Courier New isn't installed"
    required: true
    manual: false
---

# Draw cursive syntax spans in editor.cursive_font_family with its OpenType features, scaled so its advance matches the editor font's, and as italic when that family is unset or not installed

## Problem

USER-approved feature (12-18): **cursive as its own font style, separate from italic.** Comments stay
italic. A theme marks other captures `cursive`, and the editor draws them in a script italic the user
picks: Victor Mono, Operator Mono, Cascadia Code with `ss01`, or MonoLisa with `ss02`. No font is bundled.

The previous card (T2570) added `FontStyle::cursive` and the settings
`editor.cursive_font_family` / `editor.cursive_font_features`. fe-gpui still ignores both. There are
two obstacles:
- `Faces` (`crates/fe-gpui/src/element.rs` ~:895) keeps a styled face only if its `m` advance equals
  the plain font's. A second family almost never matches, so `Faces` would draw cursive in the plain face.
- gpui shapes a row at one size (`TextRun` has a font but no size; `FaceShaping::layout` ~:1105 makes a
  single `layout_line` call). A run can't be drawn at another size inside that one layout.

## Change

**Settings to theme** (`crates/fe-gpui/src/lib.rs`, `crates/fe-gpui/src/theme.rs`)
- `EditorTheme` gains `pub cursive_font: Option<gpui::Font>`. `EditorTheme::set_metrics` (lib.rs ~:344)
  sets it from `settings.cursive_font_family`, but only when
  `kiln_platform::fonts::first_installed(&[family], cx)` finds it. The font is:
  - that family with `style: Italic` (script glyphs live in these families' italic faces);
  - `features` holding each `cursive_font_features` tag turned on (value 1);
  - plus `calt` off unless `font_ligatures` is set, as `font_features` does.

  An unset or uninstalled family gives `None`.
- `set_metrics` is what `EditorView::apply_settings` (view.rs ~:1071) already calls, so a settings change
  reaches an open editor live. `EditorTheme::set_colors` in theme.rs must carry `cursive_font` across, as
  it carries `font_features`. Check `colored` and any other full `EditorTheme` literal.

**Span style** (element.rs ~:730)
- `SpanStyle` gains `cursive: bool`, which `SpanStyle::new` copies from `FontStyle`.
- `changes_face` counts cursive, and `HighlightStyle::with_face` for `SpanStyle` ORs it in.
- Fix the `SpanStyle { … }` literals: `crates/fe-gpui/tests/styled_spans.rs` (~:89, :202, :236) and
  `crates/fe-gpui/src/element/scroll_jump_shape_tests.rs` (~:148).

**Faces and scale to fit** (element.rs)
- `Faces::index` maps cursive to the italic slot (`italic || cursive`). The row's main layout therefore
  shapes a cursive span in the italic face, or the plain face where italic fell back. Widths, carets,
  hit-testing, bidi and the file viewer (`file_viewer/element.rs`, which keeps drawing cursive as italic)
  stay unchanged.
- Add `Faces::with_cursive(self, text_system, cursive: &Font, font_size) -> Self`. Leave `Faces::new`'s
  signature alone: tests/styled_spans.rs calls it. The new method stores the cursive face and the bold
  cursive face (`BOLD_WEIGHT`). It also stores the **fit size**: `font_size × own_m / cursive_m`, where
  `own_m` is the plain font's `m` advance at `font_size` and `cursive_m` is the cursive face's. At the
  fit size, both advances are equal.
  - Bold cursive is kept only if its `m` advance at the fit size equals the cursive face's. Otherwise
    the cursive face draws it.
  - If either advance can't be measured, store no cursive face, so `cursive` draws as italic.
- Fallback rule: with `EditorTheme::cursive_font` `None`, or no fit, a cursive span draws exactly as an
  italic one.
- Drawing: `StyledShaper::shape` (~:1185, the text area's shaper) builds the row as now. Then, for each
  cursive span, it shapes that span's text alone in the cursive face at the fit size. The result is an
  overlay on fe-gpui's `Line` (~:512): its x is the span's start x in the main layout, and it has its
  own colour runs. The main layout drops the glyphs whose byte index falls in a cursive span, as
  `Line::with_glyphs_moved` filters glyphs. `Line::paint` (~:556) paints the main layout, then each
  overlay at `origin.x + x`, moved vertically so its baseline sits on the row's.
- Strikethrough and decorations on a cursive span still draw from the main layout's decoration runs.
- `keep_ligatures` (~:943) treats a cursive span's edges like any other face change. An edge inside a
  ligature of the plain face moves to the ligature's end, so the overlay spans are the kept runs'
  cursive extents, not the raw spans. Make sure a cursive run stays a distinct `TextRun` even where the
  italic slot fell back to the plain font, for example by a font that differs only in features. Without
  that, `keep_ligatures` never sees its edges.
- Resolve the cursive faces lazily, as `FaceShaping` resolves `Faces`, so rows without cursive cost
  what they do now.

**Tests** (new files)
- `crates/fe-gpui/tests/cursive_faces.rs` uses the shared CoreText app in
  `tests/support/core_text.rs` (`#[path]`, as `default_fonts.rs` does). The bundled Instrument Serif
  stands in as the cursive family: it's always installed and its advance differs from Spline Sans
  Mono's. Gate CoreText assertions on macOS as styled_spans.rs does. Tests:
  - `cursive_is_scaled_to_the_code_advance`: at the fit size, `m` advances are equal within 0.01 px, and
    the fit size is not the editor's.
  - `a_cursive_span_keeps_the_grid`: a row `let x = 1; // note` with `x` cursive has the same glyph x
    positions for every other character as the row with nothing styled.
  - `cursive_draws_italic_without_a_family`: with no cursive font, the runs equal the runs of the same
    span styled italic.
  - `a_cursive_edge_inside_a_ligature_moves_to_its_end`: model it on
    `a_face_change_inside_a_ligature_moves_to_its_end`.
- `crates/fe-gpui/src/cursive_font_tests.rs`, an in-crate `#[cfg(test)] mod` in lib.rs, models
  `font_ligatures_tests.rs`. Tests:
  - `an_uninstalled_family_has_no_cursive_font`.
  - `cursive_features_reach_the_font`: `["ss01"]` gives `("ss01", 1)` in `cursive_font.features`, and
    `calt` follows `font_ligatures`.
  - `changing_the_setting_changes_an_open_editor`: `apply_settings` with a family set, then unset.
- Screenshot golden: add one scene to `crates/fe-gpui/examples/screenshots/scenes.rs`, after the loop
  as `inline_diagnostics_overhang` is. It shows a Rust sample whose `keyword` captures are styled
  cursive (set on the theme the scene builds; no bundled theme changes) with
  `cursive_font_family = "Courier New"` (its italic face ships with every Mac, and its advance differs from Spline Sans Mono's, so the scene shows scale-to-fit). When `first_installed(&["Courier New"])` is `None`, print
  `skipped: cursive_spans needs Courier New` and don't fail. The golden is
  `crates/fe-gpui/examples/screenshots/golden/cursive_spans.png`. Inspect it before committing: keywords
  are in the script face, and columns after them line up with the rows above.

Do not change any bundled theme (`[syntax_style]` cursive choices come later), and do not bundle a font.

## Implementation notes

- **Reused:** `Faces`/`FaceShaping`/`StyledShaper`/`Line` (element.rs) are extended, not copied:
  `Faces::with_cursive` (fit in `CursiveFaces::fit`), `Faces::cursive_font`, `Faces::cursive_runs`,
  `FaceShaping::with_cursive`, `StyledShaper::with_cursive`, and a `cursive` overlay on `Line`.
  `kiln_platform::fonts::first_installed` decides whether the family is installed. The shared CoreText
  app `tests/support/core_text.rs` is now included once in lib.rs (`crate::core_text`) for both the
  new `cursive_font_tests` and `element/scroll_jump_shape_tests.rs`, which used to include it itself,
  so the lib test binary builds the Mac text system once before `main`.
- **Cursive runs stay distinct.** `text_runs` shapes a cursive span (when a cursive family was fitted)
  in the italic slot's font with a private-use feature tag added (`CRSV`, value 0 or 1 for bold), so
  it's a `TextRun` and font run of its own beside italic text, or plain text where the italic fell
  back. `keep_ligatures` then moves its edges like any face change, and `Faces::cursive_runs` reads the
  overlay extents back from the kept runs. No font defines an uppercase (private) tag, so the
  glyphs are unchanged.
- **Deviation: see-through, not dropped.** The row's layout keeps the glyphs of cursive spans and
  paints them with a transparent colour (`CursiveOverlay::hidden`), rather than leaving them out as
  `with_glyphs_moved` does. GPUI places a strikethrough from the glyphs it paints: with the glyphs
  dropped, a struck span made only of cursive glyphs lost its line, and one starting with them had it
  start late. The lines (strikes, from the main layout's decoration runs) are then exactly as for
  italic. `Line::color_at`, `drawn_strike` and the rest keep reading the real colours.
- Overlays are shaped alone at the fit size (`layout_line`, so the frame cache applies), placed at the
  main layout's x of their first byte, and moved so their baseline (`(ascent - descent) / 2` below the
  row's middle, as `paint_line` centres a layout) sits on the row's.
- `Line::with_glyphs_moved` (inline diagnostics' messages only) drops the overlay, so such a line
  draws cursive as italic.
- Test hooks: `EditorView::drawn_glyph_xs` and `drawn_cursive` (`#[doc(hidden)]`).
  `a_cursive_span_keeps_the_grid` uses `main.js`: tree-sitter-rust gives `x` in `let x = 1;` no
  capture, JavaScript gives it `variable`. Positions are compared within 0.01 px: CoreText sums
  advances per font run, so an italic or cursive run moves later glyphs by ~4e-6 px.
- Screenshot `capture` gained a `restyle` hook; only `cursive_spans` uses it. All other goldens are
  unchanged (the `UPDATE_SCREENSHOTS` run's rewrites of `markdown_fence` and `which_key_popup` were
  sub-tolerance noise and were restored).
