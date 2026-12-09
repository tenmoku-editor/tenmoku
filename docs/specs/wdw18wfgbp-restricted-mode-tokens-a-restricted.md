---
task_uid: "01m9b61rgehw1ed3wdw18wfgbp"
task: "T2397"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Tests every_bundled_theme_sets_the_restricted_tokens, restricted_tokens_meet_the_floors, restricted_tokens_meet_the_floors_with_increase_contrast and restricted_tokens_meet_the_floors_with_colour_blind_tables pass (cargo nextest run -p fe-config --test restricted_tokens), for Kiln Dark, Kiln Light and every crates/fe-config/themes/*.toml kiln-theme file, Kohiki included: text at least 4.5:1 on the ground and on state.hover over it; icon at least 3:1 on the ground, on surface.panel and on the root row's drop tint; border at least 3:1 against surface.chrome and against the ground; ground at least 0.05 from surface.chrome in OKLab; under Contrast::High the ground unchanged, text at least 7:1, icon and border at least 4.5:1"
    required: true
    manual: false
  - id: "C2"
    text: "tests::theme_tokens::high_contrast_rule_holds_for_every_shipped_theme (kiln-ui) and every_token_group_has_a_section (fe-config design_language_doc, with a ### restricted section) pass; python3 scripts/check_kiln_boundary.py passes"
    required: true
    manual: false
  - id: "C3"
    text: "Manual (screenshots, macOS): the kiln gallery screenshots pass with only gallery_theme_dark.png and gallery_theme_light.png changed (the new swatches); cargo run -p fe-workbench --example screenshots and cargo run -p fe-gpui --example screenshots pass with every golden byte-identical"
    required: true
    manual: false
---

# Restricted Mode tokens: a restricted group (ground, text, icon, border) in kiln-core, set by Kiln Dark and Light and every bundled theme, meeting contrast floors at normal contrast, Increase Contrast and colour-blind settings (T2326 part 1)

# The `restricted` token group in kiln-core and every bundled theme

Part 1 of 4 of Restricted Mode (split from T2326, sized l). Tokens only:
nothing draws them yet, so it lands alone; only kiln's gallery theme page
(which draws every group) changes. Parts 3 and 4 draw them.

## Change

In kiln-core `kiln/crates/kiln-core/src/theme/tokens.rs`, add a group
`restricted` with four derived tokens, so a user theme that sets none still
gets a sensible band (as T1509, c79a9ec40, added design-role tokens):

| token | what it is | rule when a theme leaves it out |
|---|---|---|
| `restricted.ground` | band, pill and chip ground | `Mix("surface.chrome", "status.warning", 0.22)` (tune) |
| `restricted.text` | label on the ground | `Same("text.primary")` |
| `restricted.icon` | shield glyph | `Same("status.warning")` |
| `restricted.border` | band edge and chip outline | `Same("status.warning")` |

Floors, held on every ground each token is drawn on (T1677 lesson: list the
grounds in the test itself, not from an impl helper):

- `restricted.text` >= 4.5:1 on `restricted.ground`, and on `state.hover`
  over it (the hovered chip).
- `restricted.icon` >= 3:1 on `restricted.ground`, on `surface.panel` (the
  tree), and on the project tree root row's drop tint over the panel.
- `restricted.border` >= 3:1 against `surface.chrome` and against
  `restricted.ground`.
- `restricted.ground` differs visibly from `surface.chrome`: OKLab distance
  >= 0.05.

**Increase Contrast** (`high_contrast`): keep the ground. Fit
`restricted.text` to >= 7:1 and `restricted.icon` and `restricted.border` to
>= 4.5:1 on their grounds with `at_least`. Extend the pass's doc comment, and
the "moved" set in kiln-ui `src/tests/theme_tokens.rs`.

**Colour-blind settings:** no `color_blind.*` override; check the floors hold
with each theme's `color_blind` tables applied.

**Every theme sets them.** Kiln Dark and Kiln Light
(`kiln/crates/kiln-core/themes/dark.toml`, `light.toml`; Tenmoku Dark and
Light get their chrome from these), and every bundled kiln-theme file under
`crates/fe-config/themes/` (Kohiki included) gets a `[restricted]` table with
values chosen to meet the floors: run a WCAG + OKLab script on the hexes
before writing tests (T1512). Light themes need a darker amber than their
`status.warning` for the icon and border. The test reads every
`themes/*.toml`, so any later theme must set the table too.

`docs/design-language.md`: a `### restricted` heading with the four tokens
(`design_language_doc` requires one per group).

## Screenshots

kiln's gallery theme page draws every group: regenerate only
`gallery_theme_{dark,light}.png`; every other kiln, fe-gpui and fe-workbench
golden stays byte-identical (`git checkout` any UPDATE rewrote). Mac.

## Tests

New file `crates/fe-config/tests/restricted_tokens.rs`: every theme file sets
the table; the floors hold at normal contrast, under `Contrast::High`, and
with the colour-blind tables, for Kiln Dark and Light and every bundled
theme. kiln tests may not read fastedit's themes
(`python3 scripts/check_kiln_boundary.py`).

## Implementation notes

- kiln-core `tokens.rs`: the `restricted` group (ground, text, icon, border) last
  in `tokens!`, its four rules last in `RULES` as the spec's table gives them.
  `high_contrast` pins the ground in its `resolve` set and fits the three marks
  with the existing `at_least` on their grounds (`restricted_grounds`, private):
  text to `HIGH_CONTRAST_TEXT` on the ground and the pass's own `state.hover`
  over it, icon and border to `HIGH_CONTRAST_FAINT` (4.5:1, reused rather than a
  new constant) on ground, panel and drop-tinted root row, and chrome and
  ground. Reused `over`, `surface_grounds`, `at_least`, `contrast_ratio`.
- The drop tint's 0.2 opacity is kiln-ui `tree_row.rs:123 DROP_ALPHA`. kiln-core
  can't read kiln-ui, so it is restated as a private `DROP_TINT` in
  `tokens.rs` and in the test. Sharing it would mean moving `DROP_ALPHA` into
  kiln-core, but tree_row.rs is out of scope.
- Values were chosen with a WCAG + OKLab script over every theme's resolved
  grounds, Increase Contrast's hover included. The ground is
  the rule's mix (chrome 22% towards the warning) in every theme. Text is
  `text.primary` except Kiln Dark (its `on_accent`/active-tab `#c8ccd4`;
  primary is 3.9:1) and Ember (its active tab's `#e3d6c3`; 4.4:1). Icon and
  border are `status.warning` except in Kiln Light (`#925e0c`), Catppuccin
  Latte (`#b24608`) and Light 2026 (`#7e6700`), where the warning is under 3:1.
  Tenmoku Dark and Light are not kiln-theme files; they take Kiln's tables.
- `crates/fe-config/tests/restricted_tokens.rs` lists its grounds itself
  (T1677). Its OKLab distance uses `kiln_core::theme::oklab`, added beside
  `luminance` and `contrast_ratio` in `tokens.rs` (review a24840 F2) rather
  than a fourth copy. The three older test-local copies can switch to it in a
  follow-up (out of scope): `crates/fe-config/tests/yohen_hakuji_contrast.rs:120`,
  `yohen_comment_grey.rs:70`, `color_blind.rs:151`.
- Screenshots (review a24840 F1, rev 3): the gallery's Theme page is far
  taller than its 1000x640 scene, and an offscreen window is capped at 1052
  logical px, so a taller scene can't show `restricted`. Instead
  `gallery/pages/mod.rs` has `scroll_to_end(id)`: the next `page_root` with
  that id tracks a `ScrollHandle` set to `scroll_to_bottom` (a thread-local
  slot, taken on first draw, since ScrollArea keeps its first handle).
  `gallery-screenshots/main.rs::capture` asks for it for `Page::Theme`, so
  `gallery_theme_{dark,light}.png` now show agent, vcs and restricted. The
  other four gallery goldens are byte-identical, and the fe-gpui and
  fe-workbench goldens and the token probe pass unchanged.
- `cargo nextest run --workspace`: 13959 of 13960 tests pass. The one failure is
  `fe-config::design_role_tokens new_roles_resolve_to_todays_colours`, out of
  scope: its `added` list (all of `TOKEN_KEYS` not in the T1509 snapshot, `file_icon.*`
  excepted since T1517) now holds `restricted.*`.
  After the respec it skips `restricted.*` as it does `file_icon.*`, pointing
  at restricted_tokens.rs.
