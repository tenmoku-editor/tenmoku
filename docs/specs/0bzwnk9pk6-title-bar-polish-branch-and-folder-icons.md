---
task_uid: "01m8hqk85y94eer00bzwnk9pk6"
task: "T2195"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Branch icon: Icon::GitBranch at 14 px in list.icon before the branch name, inside the button (same hover and click), through one new optional kiln Button slot; accessible names and tooltips unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "Truncation: in a narrow bar the order is icon, name, arrows, chevron, all inside the widget; the name ends in an ellipsis and the rest keep their width (title_bar::icons_tests); existing title_bar and title_bar_b3 tests pass unchanged; in git_sync_ui only the_counts_stay_when_a_long_branch_name_ellipsizes changes, to measure the arrows (12 px icon + 2 px gap + count at UI_SMALL) instead of the old text, and the rest pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "Sync arrows: outgoing as an arrow-up-right icon and count in vcs.added, incoming as an arrow-down-left icon and count in vcs.modified, each only when non-zero, over 99 shown as 99+ (Badge's rule, shared), drawn by crate::git::sync_arrows; new Lucide icons at stroke 1.75 with icons! variants and THIRD_PARTY.md appended (Lucide and Feather lists)"
    required: true
    manual: false
  - id: "C4"
    text: "Muted chevrons: the project and branch chevrons draw in list.chevron, through a Button icon-colour setter whose default is unchanged"
    required: true
    manual: false
  - id: "C5"
    text: "Folder icon: Icon::Folder before the project name, as for the branch"
    required: true
    manual: false
  - id: "C6"
    text: "Bar height, traffic-light inset, widget gap and max widths unchanged; no new colour tokens; no separator"
    required: true
    manual: false
  - id: "C7"
    text: "Every screenshot golden that moves is regenerated on macOS and named in the handover (expect workbench.png; kiln gallery goldens unmoved); a before/after screenshot of the bar on a repo both ahead and behind, with a long branch name, is attached (manual)"
    required: true
    manual: false
---

# Title bar polish: branch and folder icons, muted chevrons, and ahead/behind as green up-right and blue down-left arrows

The user: "Let's improve the visual styling of the top bar a bit. Maybe a branch icon before the branch name. Something like that." Then: "Folder icon on project, Muted chevrons, Let's do something similar to jetbrains for showing if we're behind ahead of origin. ... shows an angled blue arrow ponting down for changes on the server and I think it's a green angled arrow pointing up for us being ahead. ... Don't copy it outright by maybe we can take some inspiration."

# Title bar polish: branch and folder icons, muted chevrons, angled sync arrows

## Today (main)
`crates/fe-workbench/src/title_bar.rs` draws back/forward (16 px IconButtons), then
the project widget and the branch widget side by side, 2 px apart, no slash
(design-system.md: "Project and branch side by side, no slash"), then the agents
chip (Bot, 14 px). Both widgets come from `widget()`: a ghost kiln `Button` with
`.icon(Icon::ChevronDown)` and `.flex_row_reverse()`, so the chevron is drawn
last. The branch's ahead/behind counts are text from `crate::git::sync_counts`
(`↑2 ↓1`, git.ftl `workbench-git-sync-ahead/behind`) in `after_icon`, 12 px, in
the label colour. The label already carries git's `*` `+` `!` marks. kiln `Button`
has no slot before the label while its row is reversed (children: icon,
after_icon, label).

## What to do
1. **Button slot.** Add one optional slot to kiln-ui `Button` for an element on
   the label's far side from the icon (after the label in children order, so
   before it when the row is reversed), `flex_none`, doc-commented like
   `after_icon`. Add a setter for the icon's colour (default: the button's
   text colour, as today). Both are unused by every other caller, so kiln's
   gallery goldens don't move.
2. **Branch icon.** `Icon::GitBranch` (already bundled) before the branch name,
   inside the button so it shares its hover and click: 14 px (kiln's button
   icon size, as the agent chip's Bot), `flex_none`, `list.icon`, selector
   `title-branch-icon`. Decorative: accessible names and tooltips unchanged.
3. **Folder icon.** `Icon::Folder` before the project name the same way,
   selector `title-project-icon`.
4. **Muted chevrons.** The project and branch chevrons in `list.chevron`.
5. **Angled sync arrows.** Replace the `↑2 ↓1` text, in today's order, with:
   outgoing (ahead), an arrow-up-right icon and the count, in `vcs.added`
   (Celadon, the design's green); then incoming (behind), an arrow-down-left
   icon and the count, in `vcs.modified` (Ruri, the design's blue). Each shows only when non-zero; a
   count over 99 reads `99+`. Not `status.info`: it's the rust accent, and the
   design says the accent is never a second accent. Icons at 12 px, counts at
   UI small (11 px), 2 px between icon and count, 6 px between the pairs.
   Draw them with one shared helper, `crate::git::sync_arrows(ahead, behind, cx)`,
   beside `sync_counts` in `git.rs`, so the branches menu can reuse it (follow-up
   card). For the cap, make kiln-ui Badge's `99+` rule an associated fn
   (`Badge::count_text(usize) -> SharedString`) and use it from both places, not
   a third copy. Keep the `title-branch-sync` selector on the arrows' container,
   record `sync_counts`' text in `DRAWN` as today, and keep the accessible name
   (`workbench-chrome-branch-synced`) and the tooltip as they are, so the
   existing `src/tests/git_sync_ui.rs` asserts pass unchanged.
6. **New icons.** Lucide 1.52.0 @ 500620a2 has `arrow-down-left.svg` and
   `arrow-up-right.svg`. kiln-ui has neither. Copy both, edit them to
   `stroke-width="1.75"` (`tests::icon_stroke`), add `icons!` variants
   `ArrowDownLeft`/`ArrowUpRight` in file_icons.rs. Both come from Feather: append
   them to THIRD_PARTY.md's Lucide file list and to its Feather-derived (MIT)
   list. THIRD_PARTY.md is shared_append_only: append only, and it isn't in
   scope.

Use existing tokens only. Don't change the bar's height (38 px), the
traffic-light inset, the widgets' gap and max widths. Add no separator.
Truncation: in a narrow bar the order stays icon, name, arrows, chevron, all
inside the widget. The name ends in an ellipsis. The icon, arrows and chevron
keep their width.

## Tests
New tests go in a new file, `crates/fe-workbench/src/tests/title_bar_icons.rs`,
declared from `title_bar.rs` with `#[cfg(test)] #[path = "tests/title_bar_icons.rs"]
mod icons_tests;`, not from `src/tests/mod.rs` (T1740/T1741 hold it). They cover:
icon order and containment at a narrow width; arrows only when non-zero; `99+`;
the arrow colours being the two tokens. Existing title_bar, title_bar_b3 and
git_sync_ui tests pass unchanged.

## Goldens and evidence
Regenerate every screenshot golden that moves, on macOS, in this change
(`UPDATE_SCREENSHOTS=1 cargo run -p fe-workbench --example screenshots`; also
run `cargo run -p kiln --example gallery-screenshots`, which must not move). Name
each changed golden in the handover, checked with `git status` (UPDATE rewrites
unchanged ones byte-identical). Expect `golden/workbench.png` to move, for the
folder icon and the chevron. Its demo project isn't a repository, so it has no
branch. Attach a before/after screenshot of the bar on a repository whose branch
is both ahead and behind its upstream, with one long branch name. One line in
docs/design-language.md's "Sizes and tints" table for the title-bar icons, and
one noting incoming = `vcs.modified`, outgoing = `vcs.added`.

## Implementation notes

- **Reused and extended:** kiln-ui `Button` got `after_label` (the slot on
  the label's far side from the icon) and `icon_color` (default: the
  button's text colour), both unused elsewhere, so the kiln gallery goldens
  didn't move. Badge's `99+` rule is now `Badge::count_text`, used by
  `Badge::text` and `crate::git::sync_arrow_parts`. The arrows are drawn by
  `crate::git::sync_arrows`, beside `sync_counts`, which still gives the
  accessible name and `DRAWN`'s text.
- **Tests** (`src/tests/title_bar_icons.rs`) render the bar's `left()` for a
  hand-made `State` in a host view, with no git repository, so the widths and
  counts are exact. Selectors: `title-project-icon`, `title-branch-icon`,
  `title-branch-sync` (the arrows' container), `sync-ahead`, `sync-behind`.
- **Icons:** Lucide 1.52.0 @ 500620a2 `arrow-up-right` and `arrow-down-left`,
  stroke edited to 1.75. Both are in Lucide's LICENSE Feather list. THIRD_PARTY.md
  gets them in the Lucide row and a bullet in the Feather list.
- **Rev 2 (scope added by the lead):**
  - `git_sync_ui.rs` `the_counts_stay_when_a_long_branch_name_ellipsizes`
    now measures the ahead arrow (12 px icon + 2 px + its count at
    `UI_SMALL`) where it measured the text `↑2`. Its narrow window is 360 px
    wide, not 300. The two icons add 43 px of fixed width (14 px + a 4 px
    gap each, plus the arrows' 6.6 px over the old text), so at 300 px both
    names were 0 px wide and its "the name is truncated, not gone" assert
    couldn't hold.
  - Goldens: every fe-workbench scene draws the title bar, so all 11 moved:
    `workbench`, `markdown_{dark,light}`, `plugin_panel_{dark,light}`,
    `plugin_panel_grid_{dark,light}`, `setup_wizard_{dark,light}` and
    `file_icons_{dark,light}`. Rendered on HEAD~1, this Mac already differs
    from the committed `file_icons_*` (324 px) and `setup_wizard_*` (about
    2,300 px), so those four also carry that earlier drift. The kiln gallery
    goldens didn't move.
  - `kiln/THIRD_PARTY.md` names both icons in its Lucide row and Feather
    list, as THIRD_PARTY.md does.
  - Already wrong before this card: THIRD_PARTY.md's "The 140 SVGs" count
    and the missing `bell-off.svg` in the Lucide row. Left as they are.
