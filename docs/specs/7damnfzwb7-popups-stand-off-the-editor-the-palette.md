---
task_uid: "01ma0pg9n39zsrte7damnfzwb7"
task: "T2547"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "PaletteFrame, MenuPanel and Prompt draw surface.raised with a 1 px border.control edge and the float shadow (SHADOW_FLOAT, strong on a dark fill, weak on a light one), and Tooltip the same fill and edge with no shadow, in Kiln Dark, Kiln Light and both under Increase Contrast (tests::float_surfaces::overlays_draw_the_raised_surface_with_a_control_edge_and_the_float_shadow)"
    required: true
    manual: false
  - id: "C2"
    text: "In every bundled theme, as it is and under Increase Contrast, a dark theme's surface.raised is at least 1.06:1 against its editor background, and a light theme's is that or its border.control is at least 1.2:1 against both raised and background; VS Code Dark Modern's raised and popover_background are #262626 (every_bundled_theme_sets_its_popups_apart_from_the_editor)"
    required: true
    manual: false
  - id: "C3"
    text: "One float shadow in the workspace: kiln-ui exports float_shadow and the floating-surface helper; fe-workbench git_log::float_shadow re-exports it and fe-gpui hover.rs's copy is gone; the branches menu, the settings select's menu and the shortcuts editor's menu use the helper, and the toast, Git log card and hover tests pass unchanged (tests::toast_b3::the_card_is_the_raised_surface_with_the_float_shadow_and_radius_10, tests::git_log_b3::the_card_is_the_raised_surface_with_the_float_shadow_after_300_ms)"
    required: true
    manual: false
  - id: "C4"
    text: "Manual (Mac): the fe-workbench, fe-gpui and kiln gallery screenshot examples match their goldens with none rewritten (or each one moved is regenerated and named), and the fe-workbench audit passes with the command_palette, file_finder, prompt, editor_menu, branch_menu and project_tree_menu probes on surface.raised; command_palette_dark/light and file_finder_dark captures attached"
    required: true
    manual: false
---

# Popups stand off the editor: the palette and every picker (Go to Line, Go to File, command palette), PopupMenu and menu panels, prompts and tooltips draw surface.raised with a border.control edge and the float shadow instead of the panel colour; VS Code Dark Modern's raised surface lifted to #262626

User report (2026-12-16): "The popup selectors blend in a bit too much with the background." The screenshot shows Go to Line ("Line or line:column…", "Line 27 of 86") open at the top centre over the editor in Yohen, the default dark theme. Its fill reads as the editor's colour, its 1 px edge is barely visible, and it shows no shadow, so it looks like part of the editor.

## The defect

The design says floating things sit on the overlay surface, `surface.raised`, with the float shadow and a 1 px edge. docs/design/design-system.md › Surfaces ("Overlay … Popups, hover cards, menus, toasts") and "Only floating things cast a shadow (overlay: 0 12px 32px at 55% black in dark, 14% in light, plus a 1 px hairline)"; docs/design-language.md › surface (`surface.raised`: "What floats over content: menus, popovers, palettes"). The toasts, the Git log's commit card, the debug toolbar and the hover card already follow this. The palette family and kiln-ui's other overlays don't:

- `kiln/crates/kiln-ui/src/palette.rs:107-111` `PaletteFrame` paints `.bg(colors.surface.panel)`, an edge in `border.default` and GPUI's `shadow_lg()`. Every `kiln_shell::Picker` renders through it (`kiln/crates/kiln-shell/src/picker.rs:725`): the command palette, Go to File, Go to Line (`crates/fe-workbench/src/go_to_line.rs`), the symbol picker, the theme picker, the tab switcher and the sign-in and askpass modals.
- `kiln/crates/kiln-ui/src/menu_bar.rs:278-282` `MenuPanel`, the panel behind `PopupMenu` (the editor and project-tree context menus, and every other PopupMenu) and the in-window menu bar, has the same panel fill, `border.default` and `shadow_lg()`.
- `kiln/crates/kiln-ui/src/prompt.rs:205-209` `Prompt` has the same panel fill, `border.default` and `shadow_lg()`.
- `kiln/crates/kiln-ui/src/tooltip.rs:102-104` `Tooltip` has a panel fill and a `border.default` edge.
- Three fe-workbench popups copy that look by hand: the branches menu (`crates/fe-workbench/src/git_branch_menu.rs:1669-1673`), the settings select's menu (`crates/fe-workbench/src/settings_editor_controls.rs:767-773`, `ui.panel_background` and `shadow_md`) and the shortcuts editor's menu (`crates/fe-workbench/src/shortcuts_editor.rs:1104-1108`).

In Yohen, `surface.panel` (#17120f) is darker than the editor (#1c1613): 1.04:1 against it. `border.default` (#2e251e) is 1.13:1 on the panel. GPUI's `shadow_lg` is a faint black that a dark editor swallows. The surface the design asks for, `surface.raised` (#2a211c), is 1.14:1 against the editor, and the control border (#4a3a2e, Yohen's own `popover_border`) is 1.45:1 on it.

A second, smaller gap is in the tokens. VS Code Dark Modern's `surface.raised` (#202020) is 1.01:1 against its editor (#1F1F1F) and its `border.default` (#2B2B2B) is 1.15:1, so even the right surface wouldn't stand off there.

## The fix

1. **One floating-surface look in kiln-ui.** Next to `SHADOW_FLOAT` in `kiln/crates/kiln-ui/src/roles.rs`, export from `lib.rs`:
   - `float_shadow(fill: Hsla) -> BoxShadow`, moved from `crates/fe-workbench/src/git_log.rs:344-359`: 55% black on a dark fill, 14% on a light one.
   - A helper that styles an element as a floating surface: fill `surface.raised`, a 1 px edge in `border.control`, and that shadow. The edge is the design's control border, as Yohen's and Hakuji's editor popovers already use (`popover_border`). It's stronger than the Line hairline, which is near invisible on the raised fill in Yohen (1.05:1). Increase Contrast lifts `border.control` to the muted text's strength (`high_contrast`, `kiln/crates/kiln-core/src/theme/tokens.rs`), so the edge gets stronger there without extra code.

   You name it and choose its shape, a builder or a `Styled` extension. Add it to `docs/components.md`.
2. **The overlays use it.** `PaletteFrame`, `MenuPanel` and `Prompt` take the whole look. `Tooltip` takes the fill and edge but no shadow, because a 32 px shadow under a one-line tooltip is too heavy and the design doesn't list tooltips as overlays. The branches menu, the settings select's menu and the shortcuts editor's menu drop their hand-written fill, border and shadow for the helper. Radii, padding and layout stay as they are.
3. **The old copies go through it.** In `crates/fe-workbench/src/git_log.rs`, `float_shadow` becomes `pub(crate) use fe_ui::float_shadow;`. `toast.rs`, `debug_toolbar.rs` and `tests/git_log_b3.rs` import it from there, so they don't change. `crates/fe-gpui/src/hover.rs:1515-1578` drops its copy (the `SHADOW_*` consts and `float_shadow(&EditorTheme)`) and calls the kiln-ui one with `theme.popover_background`. fe-gpui already depends on kiln-ui as `fe_ui`, so the comment saying it can't is stale.
4. **Dark Modern's raised surface.** In `crates/fe-config/themes/vscode-dark-modern.toml`, set `[surface] raised` and `[editor] popover_background` from #202020 to #262626: 1.09:1 against the editor and 1.17:1 against the panel. Leave a comment that this departs from upstream's `editorWidget.background` so popups stand off the editor. Update that theme's `surface.raised` line in the `BEFORE` snapshot of `crates/fe-config/tests/design_role_tokens.rs` (line ~500) to #262626, noting this card. No other bundled theme value changes.
5. **Docs.** In docs/design-language.md › Radii and shadows (lines 437-438), say that the palette, prompts, menus and the hand-built popups now use the float look, and that tooltips take the fill and edge. Under Border, say that floating surfaces take `border.control` as their edge.

### Light themes keep the design's white overlay

The design sets Hakuji's overlay to `#ffffff + shadow`, the same as its editor. `crates/fe-config/tests/yohen_hakuji_values.rs` pins that value to the design table, and Kohiki follows the same idea. Making their overlays darker would merge them with the panel (#f7f7f9), which menus open over. In a light theme the 14% shadow and the control edge (Hakuji 1.65:1, Kohiki 1.77:1) set the popup apart. So the token criterion (C2) asks a dark theme for a fill that differs from the editor, and a light theme for that fill or a visible edge. If the lead or USER wants fill separation in light themes too, Hakuji's design row and its pinning test change with it, and that call belongs to them.

## Tests

### Regression 1 (kiln-ui), base APIs only

New file `kiln/crates/kiln-ui/src/tests/float_surfaces.rs`, declared from `kiln/crates/kiln-ui/src/tests/mod.rs`. Test: `overlays_draw_the_raised_surface_with_a_control_edge_and_the_float_shadow`.

The recorder is the test-only switch the lead.md rule asks for (T2302 r4 pattern). Put it in `src/tests/mod.rs`, written against std and gpui types only: a thread-local list of `(&'static str, Hsla fill, Hsla edge, Vec<BoxShadow>)` and a `pub(crate) fn` that records one look. The new helper calls it under `#[cfg(test)]`, passing the widget's name. At base nothing records.

The test renders a `PaletteFrame`, a `MenuPanel` (or a `PopupMenu`), a `Prompt` and a `Tooltip`. Reuse the window and draw helpers in `tests/list.rs`, `tests/menu_panel.rs`, `tests/prompt.rs` and `tests/tooltip_text.rs` rather than writing new ones. It does this under `ThemeData::dark()`, `ThemeData::light()` and each one's `high_contrast()`. For each widget it asserts with `assert_eq!` (its message must start "assertion") that the recorded fill is `cx.theme().colors.surface.raised` and the edge is `colors.border.control`. The shadow must be one `BoxShadow` of `SHADOW_FLOAT`'s offset and blur, at `strong` on the dark themes and `weak` on the light ones. For `Tooltip` the shadow list is empty. Build the expected shadow from `SHADOW_FLOAT`'s fields in the test, because the new `float_shadow` doesn't exist at base. At base the first `assert_eq!` fails on the missing record.

Before finishing, check the base side by hand. In a scratch copy, check out the base `palette.rs`, `menu_bar.rs`, `prompt.rs`, `tooltip.rs`, `roles.rs` and `lib.rs`, keep `src/tests/**`, and run `cargo test -p kiln-ui --no-run`.

### Regression 2 (fe-config), base APIs only

New file `crates/fe-config/tests/raised_surface_separation.rs`. Test: `every_bundled_theme_sets_its_popups_apart_from_the_editor`. Take Kiln Dark, Kiln Light and every `crates/fe-config/themes/*.toml`, loaded as `design_role_tokens.rs::themes()` does. Check each as it is and through `ThemeData::high_contrast()`, using `kiln_core::theme::{contrast_ratio, over}` (no new contrast or OKLab helper):

- A dark theme needs `contrast_ratio(over(raised, bg), bg) >= 1.06`.
- A light theme needs that, or `border.control` at least 1.2:1 against both the raised fill and the editor background.

Before the fix only VS Code Dark Modern fails (1.01:1 fill, 1.15:1 edge). Yohen's panel colour, the fill the palette uses today, would fail at 1.04:1.

### Existing tests

These must pass unchanged:

- `tests::toast_b3::the_card_is_the_raised_surface_with_the_float_shadow_and_radius_10`
- `tests::git_log_b3::the_card_is_the_raised_surface_with_the_float_shadow_after_300_ms`
- fe-gpui's hover tests

Edit only these:

- `kiln/crates/kiln-ui/src/tests/ui_theme_compat.rs`: its `what` strings list `MenuPanel`, `PaletteFrame`, `Prompt` and `Tooltip` under `panel_background` and `border`. Move those names to where they now read.
- `crates/fe-config/tests/design_role_tokens.rs`: the Dark Modern line.

## Screenshots

No golden shows a palette, menu, prompt or tooltip. The UI audit says so for the palette (docs/decisions/25w38k498b-ui-polish-audit.md P2/P18: "no golden shows the palette"). The hover card's shadow stays the same pixels. So these should all match with nothing rewritten:

- `cargo run -p fe-workbench --example screenshots` (goldens in `crates/fe-workbench/examples/screenshots/golden/`)
- `cargo run -p fe-gpui --example screenshots`, including `which_key_popup.png`
- `cargo run -p kiln --example gallery-screenshots` (`gallery_*_{dark,light}.png`)

If one does change, regenerate it with `UPDATE_SCREENSHOTS=1` and name it in the hand-in.

The audit scenes do move. In `cargo run -p fe-workbench --example screenshots -- audit target/ui-audit`, change these probes from `surface.panel` to `surface.raised`:

- `crates/fe-workbench/examples/screenshots/audit/command_palette.rs`: 2 probes
- `crates/fe-workbench/examples/screenshots/audit/file_finder.rs`: 1 probe
- `crates/fe-workbench/examples/screenshots/audit/prompt.rs`: 1 probe
- `crates/fe-workbench/examples/screenshots/audit/editor_menu.rs`: 3 probes
- `crates/fe-workbench/examples/screenshots/audit/branch_menu.rs`: 1 probe
- `crates/fe-workbench/examples/screenshots/audit/project_tree_menu.rs`: 1 probe

Re-check any `list.row_selected` probe there that sits over the old panel fill. Run it on the Mac (Metal), not on Linux, and attach `command_palette_dark.png`, `command_palette_light.png` and `file_finder_dark.png`.

## Out of scope

- The rest of the palette's B3 restyle (audit P18/CP3: radius 10, a 13 px input with a search icon, right-aligned keycaps, the count line).
- Shadows on the editor's completion and signature-help popovers (`crates/fe-gpui/src/completion_menu.rs:1015`, `signature_help.rs:522`). Their fill is already `popover_background`, distinct in every dark theme.
- The breakpoint menu (`crates/fe-gpui/src/view/breakpoints.rs:644`). T2185 moves it onto PopupMenu, which gives it this look.
- The setup wizard's card (`crates/fe-workbench/src/setup_wizard.rs:1369-1373`, already raised, with `shadow_lg`).
- Retuning `border.control` in any theme.

## Implementation notes

Name the reused pieces: `SHADOW_FLOAT`, the moved `float_shadow`, the kiln-ui test helpers, and `design_role_tokens.rs`'s theme loading (if you copy it, say why it can't be shared).

### Done (worker)

- **The helper**: `FloatSurface`, a `Styled` extension in
  `kiln/crates/kiln-ui/src/roles.rs` next to `SHADOW_FLOAT`, exported with
  `float_shadow` from `lib.rs`. `.float_surface(who, colors)` sets
  `surface.raised`, `border_1()` in `border.control` and
  `float_shadow(surface.raised)`; `.float_surface_flat(who, colors)` is the
  tooltip's, without the shadow. `who` is a kebab-case name
  (`palette-frame`, `menu-panel`, `prompt`, `tooltip`, `branches-menu`,
  `settings-select-menu`, `shortcuts-menu`): only the `#[cfg(test)]`
  recorder reads it. Kebab-case because the l10n lint's R1 reports a
  capitalised literal such as `"PaletteFrame"`.
- **Reused**: `SHADOW_FLOAT` (the shadow's fields); `float_shadow`, moved
  from `crates/fe-workbench/src/git_log.rs` (now `pub(crate) use
  fe_ui::float_shadow;`, so `toast.rs`, `debug_toolbar.rs` and
  `tests/git_log_b3.rs` are unchanged); fe-gpui `hover.rs` drops its
  `SHADOW_*` consts and `float_shadow(&EditorTheme)` for
  `fe_ui::float_shadow(theme.popover_background)`. The kiln-ui test uses
  `tests::draw` and the prompt flow of `tests/prompt.rs` (`set_prompt_builder`
  + `window.prompt`); `menu_panel.rs`'s `Menu` and `list.rs`'s `Switcher`
  carry behaviour of their own, so a three-line host view renders a bare
  `PaletteFrame`, `MenuPanel` and `tooltip_text` view instead.
- **Theme loading**: `raised_surface_separation.rs` doesn't copy
  `design_role_tokens.rs::themes()` (a private fn of another test binary).
  It loads the same set through the public
  `fe_config::themes::bundled_themes()` + `ThemeData::from_file`, after
  Kiln's two bases.
- **The recorder** is `tests::record_float` / `take_floats` in
  `kiln/crates/kiln-ui/src/tests/mod.rs`, a thread-local list as the spec
  describes.
- `PaletteFrame`'s input and preview dividers and `MenuPanel`'s separators
  stay `border.default`; `ui_theme_compat.rs`'s `what` strings say so.
- Audit `list.row_selected` probes: the audit themes' `list.row_selected`
  is opaque (a plain `probe` refuses a translucent token), so none read
  the fill under them and none changed.
- **Screenshots (Mac, Metal)**: fe-gpui's 17 (which_key_popup included) and
  the kiln gallery's 6 match, none rewritten. 14 fe-workbench goldens failed
  at base already, each diff only the sidebar's Bookmarks section
  (T2325/T2522) with no popup in any: regenerated with
  `UPDATE_SCREENSHOTS=1` (round 2) and named here: workbench,
  markdown_dark, markdown_light, setup_wizard_dark, setup_wizard_light,
  file_icons_dark, file_icons_light, language_icons_dark,
  language_icons_light, language_icons_families_dark,
  language_icons_families_light, kohiki_workbench, restricted_mode_dark,
  restricted_mode_light. The three it rewrote that already matched
  (plugin_panel_grid_dark/light, remote_pill_reconnecting) were restored.
  A rerun then passes all 23; remote_pill_reconnecting's spinner angle is
  random, so it can miss by 0.001% on some runs.
- **Audit**: the command_palette, file_finder, prompt, editor_menu and
  project_tree_menu probes pass on `surface.raised`. branch_menu's two
  probes were stale before this card (the search field moved the first
  row down): they now read `list.row_selected` at y 102 and
  `surface.raised` at y 125; the round-2 rerun passes them in both themes.
  `inbox_{dark,light}`'s probe at (621, 403) (`state.selected` over
  `surface.raised`) fails at base too: the task row now ends above y 403,
  which lands on the Earlier header. The inbox draws none of the changed
  widgets. Respecced into scope (rev 2): the probe moves to y 360, on the
  task row in both captures.
