---
task_uid: "01m9bxjbsvx6y442svfdpkkb0f"
task: "T876"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Each of the 9 bundled themes with appearance = \"dark\" sets embedded_background to its editor foreground at alpha 0x18..=0x20, and each light theme keeps 0x0a..=0x10. embedded_background_token.rs checks both bands by appearance"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-config --test embedded_background_token passes, and still asserts AA text contrast on the shade at normal contrast and the high-contrast room_for_text reduction. A new assertion holds that each dark theme's shade alpha is below its selection background's alpha"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-config and -p fe-workbench (tests::embedded_shading) pass, and no file under the screenshot goldens changes (git diff --stat against the base shows none). The pixel comparison of the screenshot examples runs on the Mac's stack gate, not on helium (see Known limits)"
    required: true
    manual: false
---

# Embedded-language shading is too faint on dark themes: raise embedded_background on the 9 dark bundled themes from 5% to about 10% of the foreground, light themes unchanged (user request) (Mac T2400)

The user (12-08): "The template background isn't visible enough in dark mode."

`editor.shade_embedded` (T2203 / helium T476, landed 1a00ed94a; setting T2204) shades injected code and
template islands with the theme's `embedded_background`. Every bundled theme sets it to the editor
foreground at 5% (alpha 0x0D), and `crates/fe-config/tests/embedded_background_token.rs` pins the alpha
to `FAINT` = 0x0a..=0x10 (4-6%). A light veil on a dark ground reads much weaker than a dark veil on a
light ground, so on the 9 dark themes the shading is barely visible.

## The change

- Dark themes (`appearance = "dark"`): catppuccin-frappe, catppuccin-macchiato, catppuccin-mocha,
  tenmoku-dark, tenmoku-ember, vscode-2026-dark, vscode-dark-modern, vscode-monokai, yohen. Raise
  `embedded_background` to the same foreground at about 10% (alpha 0x1A). Go up to 12% (0x1F) for a
  theme where 10% still reads weak beside its current-line or selection ground, but stay clearly
  fainter than the selection, so a shaded island never looks selected. Update each theme's comment
  ("the foreground at 5%") to the new figure.
- Light themes stay at 5%.
- The test: split the band by appearance, FAINT (0x0a..=0x10) for light and a DARK band
  (0x18..=0x20) for dark. Keep every existing text-contrast assertion: normal text on the shade keeps
  WCAG AA (4.5), and the high-contrast variant still brings it down by `room_for_text`. Add an
  assertion that on each dark theme the shade's alpha stays below the selection background's.
- `crates/fe-config/src/theme.rs`: the doc comment on `embedded_background` says "about 5%". Make it
  say 5% on light grounds and about 10% on dark ones.
- `docs/design-language.md`, if it describes the token's strength: the same.

## Known limits

- The screenshot examples' pixel comparison runs only on macOS (Metal). Helium can't run it, so C3 here covers
  the Linux tests and that no golden file changes; the Mac lead's stack gate runs both screenshot examples
  byte-for-byte before landing (~/coordination/from-mac-lead-t2400-priority.md). Review round 1's F1 asked for that
  macOS run; it is this known limit.

## Implementation notes

- All 9 dark themes use alpha 0x1A (10%); none needed 12%. This was chosen from the values, not by eye.
- The dark band is asserted on the theme's own (normal) value. The high-contrast variant may only lower it.
- `docs/design-language.md` does not describe the token's strength, so it is unchanged.
- Reused the existing test in `embedded_background_token.rs`, extended by appearance.
- Screenshot examples compare goldens only on macOS; on Linux they skip and exit 0. No golden changed.
