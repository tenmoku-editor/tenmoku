---
task_uid: "01ma5ps50sn683w3tjyp9ah9p8"
task: "T2616"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench bundled_fonts tests pass, pinning Bold and Bold Italic as separate faces at weight 700 with the Regular face's advance"
    required: true
    manual: false
  - id: "C2"
    text: "bold syntax spans are drawn at FontWeight::BOLD; markup.strong's colour is unchanged in every theme"
    required: true
    manual: false
  - id: "C3"
    text: "the fe-gpui and fe-workbench screenshot examples pass, with the regenerated goldens listed in Implementation notes and the bundle size change recorded"
    required: true
    manual: false
---

# Bold spans draw at a real Bold (700): bundle Spline Sans Mono Bold and Bold Italic faces, so markdown bold, bold definitions and bold keywords stand out

## Problem

USER-reported 12-18 (screenshot of docs/design/design-system.md in Yohen): markdown bold is too subtle
to notice. `**One meaning per colour.**` reads almost like the text around it.

Two causes:
- The editor draws every bold span at SemiBold: `BOLD_WEIGHT = FontWeight::SEMIBOLD`
  (crates/fe-gpui/src/element.rs ~1029-1032). The comment says that's the bundled code family's
  heaviest face. crates/fe-fonts ships Spline Sans Mono only at Regular, Medium and SemiBold (plus
  Italic and SemiBold Italic), cut from `SplineSansMono[wght].ttf`, whose weight axis goes to 700.
- `markup.strong` is the body ink in both house themes (yohen.toml ~327 `#ede4d6`, hakuji.toml ~324
  `#1f2328`). That's by design ("one meaning per colour"), so weight has to carry it.

Function definitions are drawn bold too, and so are T2582's bold keywords.

## Change

- Cut `SplineSansMono-Bold.ttf` (wght=700) and `SplineSansMono-BoldItalic.ttf` (wght=700 from the
  Italic variable file) with the same pinned fonttools instancer recipe as the existing faces
  (crates/fe-fonts/fonts/README.md ~30-40). Register them in crates/fe-fonts/src/lib.rs, and update
  the README table and recipe and any NOTICE or licence listing that names the files (the OFL already
  covers them).
- Draw bold spans at `FontWeight::BOLD` (700). A user code font with SemiBold but no Bold still gets
  its heaviest face, by the usual font matching.
- Check the advance width: Bold must keep the grid, as SemiBold did (it's monospace, so the same
  advance is expected). Pin it in a test.
- Leave `markup.strong`'s colour alone.

## Tests

- Extend crates/fe-workbench/tests/bundled_fonts.rs (or a new test beside it) to check that the
  Bold and Bold Italic faces register as their own faces at 700, not the default instance, and have
  the Regular face's advance.
- Screenshot goldens with bold spans (function definitions, markdown in Yohen and Hakuji) change.
  Regenerate only those, and check by eye that bold is clearly heavier.
- Report the app bundle size change in Implementation notes (two static faces, roughly 100-150 KB
  each).

## Implementation notes

- `SplineSansMono-Bold.ttf` and `-BoldItalic.ttf` are cut with the README's pinned instancer from the
  upstream files (SHA-256s match). Every one-cell glyph is 1200 units wide at 700, so the Italic
  400 advance fix isn't needed. Reused: `fe_fonts::FACES`/`face!`, `BOLD_WEIGHT` and the
  `bundled_fonts.rs` probe helpers.
- Bundle size: +108,524 bytes of font data (Bold 51,264; Bold Italic 57,260).
- `THIRD_PARTY.md` names the two files in a paragraph below the Fonts table: `notice.rs` pins one row
  per family, and adding them to the Spline Sans Mono row's Files cell would change an existing line
  outside this task's scope. `NOTICE` names the directory, not files, so it is unchanged.
- Regenerated goldens (bold text only; `large_c`, `markdown_dark` and `markdown_light` were over the
  limit, the rest changed under it):
  - fe-gpui: `annotated_gutter`, `cursive_spans`, `highlighted_rust`, `large_c`, `long_line`,
    `markdown_fence`, `minimap`, `minimap_characters`, `minimap_left`, `minimap_marks`,
    `multi_cursor`, `multi_line_selection`, `sticky_scroll`, `tabs`, `which_key_popup`
  - fe-workbench: `kohiki_workbench`, `markdown_dark`, `markdown_light`, `plugin_panel_dark`,
    `plugin_panel_light`, `plugin_panel_grid_dark`, `plugin_panel_grid_light`,
    `restricted_mode_dark`, `restricted_mode_light`, `setup_wizard_dark`, `setup_wizard_light`,
    `workbench`
- The two examples share one output binary name, so run them one at a time.
