---
task_uid: "01m9epjh0bj9m3pk1hngxryee5"
task: "T2467"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "With 400+ branches the open menu builds and paints only the rows in view plus overdraw: tests::git_branch_menu::many::a_menu_of_hundreds_of_branches_draws_only_the_rows_in_view passes (last and middle rows have no debug bounds; Up wraps to the last row and scrolls it into view)"
    required: true
    manual: false
  - id: "C2"
    text: "Look and behaviour unchanged: row heights, separators, the menu shrinking to fit short lists, hover, click, chevron submenu, Up/Down wrap, Enter, Left/Right fold, search, press-outside; the existing tests in tests/git_branch_menu.rs (with look and tags), git_branch_menu_shift_tests.rs, git_branch_tests.rs and tests/title_bar_b3.rs pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "manual: the branch_menu audit scene (examples/screenshots/audit/branch_menu.rs) looks the same before and after; Implementation notes name the virtualised list used and the code it followed"
    required: true
    manual: false
  - id: "C4"
    text: "cargo clippy -p fe-workbench --all-targets -- -D warnings and cargo fmt --all --check pass"
    required: true
    manual: false
---

# Branches menu: draw only the rows in view (gpui list + ListState), so opening it on a repository with hundreds of branches doesn't stall the main thread (663 ms hang, 0.4.0-preview.5)

# Branches menu: draw only the rows in view (main-thread hang opening it on a big repository)

## Report

v0.4.0-preview.5 (main 51c2285f8), macOS. The hang watchdog wrote kind="hang",
thread="main", stalled_after_ms=500, duration_ms=663, resumed=true. The last
commands were `workbench.open_recent` and then `git.branches_menu`: the stall came
after the branches menu was opened from the title bar's branch widget. The repository
open was fastedit itself, which has 114 local branches, 153 remote-tracking branches
under 10 remotes, 24 tags and 14 worktrees. The menu has about 320 rows.

## Cause

No git read runs on the main thread. `list_branches` (git_branch.rs:280) runs
`Repo::discover_with`, `repo.branches()` (which includes the T2197 ahead/behind counts),
`recent_branches` (`git reflog`) and `repo.tags()` inside `cx.background_spawn`
(git_branch.rs:293-305). The menu is shown only after that listing lands.

The main-thread cost is in drawing the menu. `impl Render for BranchMenu`
(git_branch_menu.rs:1534) builds an element for every row, every frame
(`let rows: Vec<AnyElement> = (0..self.rows.len()).map(render_row)`, :1538). It puts
them all in a plain `div().overflow_y_scroll().track_scroll(..)` (:1565-1566), which
clips the rows but still lays out and paints each one.

Each branch row (`render_branch`, :1417, and `ref_row_tail`) is about 10 divs, two SVGs
and four shaped text runs: the name, the tip summary (truncated), the upstream
(truncated) and the age. It also carries an a11y node (`fe_ui::node_with`). The first
frame therefore shapes and lays out about 1,300 text runs for about 320 rows, although
only about 20 fit in the 480 px viewport (`MAX_ROWS_HEIGHT`). That frame is the stall.

Every later frame lays out every row again. A mouse move over a row runs `hover`
(:1156), which calls `cx.notify()`. `refresh_keys` (:1536) rebuilds `row_entries`
(:822) for all rows on each render.

## Fix

Build elements only for the rows in view, plus overdraw. Use GPUI's own virtualised
lists, as the repo already does:

- `gpui::list` with a `ListState` (settings_editor.rs:401 and :1284) takes the menu's
  rows at their current, varying heights: the separator is 1 px plus `my_1`, group
  titles are 22 px and items are 24 px. The menu's look stays the same. This is the
  preferred approach.
- `uniform_list` (kiln-shell `picker.rs`, `tab_switcher.rs:283`) would need every row
  at one height, which changes the look. Don't use it unless the look stays the same.

Details:

- Size the list's box to `min(sum of the rows' heights, MAX_ROWS_HEIGHT)`. The menu
  still shrinks to fit a short list, as it does today.
- Reset the `ListState`'s count wherever `self.rows` changes: at open, in `requery`
  and in `fold`.
- `scroll_to_highlighted` (:903) scrolls the list state to reveal the highlighted row,
  in place of `ScrollHandle::scroll_to_item`.
- A branch's open actions (`render_submenu`, drawn as a child of its row) still show
  beside their row. That row is highlighted, so it is in view.
- Mouse hover, click, the chevron hover, Up/Down with wrap-around, Enter, Left/Right
  folding, search and press-outside all behave as they do now. `PopupMenu` keeps the
  highlight, as now.
- kiln-ui `List` doesn't fit here, because it owns its own selection and keys and the
  menu's highlight lives in `PopupMenu`. Don't write a new list widget.
- The shared panel-list refactor is T2156 (blocked); this card doesn't wait for it.

Not in this card:

- Opening the menu before the background listing lands, with placeholder rows. The
  listing doesn't block the main thread; a separate feature card can cover this if
  wanted.
- Making `refresh_keys` cheaper. It is O(rows) string clones, small once the rows'
  elements aren't built. Don't change it unless a test shows a need.
- `recent_branches` and `tip` belong to T2258 (ProcessHost for the branch menu's git
  reads, lent to vps01). It is the same file, git_branch_menu.rs, but in other
  functions (:100-135, :670), so the two cards don't depend on each other.

## Regression test

Write it in a new file, `crates/fe-workbench/src/tests/git_branch_menu_many.rs`.
Declare it at the end of `crates/fe-workbench/src/tests/git_branch_menu.rs` the way
`look` and `tags` are declared: `#[path = "git_branch_menu_many.rs"] mod many;`.
Change nothing else in git_branch_menu.rs. Reuse the parent's private helpers through
`super::`: `fixture`, `git`, `head`, `open`, `open_menu`, `draw`, `lines`, `keys` and
`highlighted`. Don't copy a git runner or a fixture.

`a_menu_of_hundreds_of_branches_draws_only_the_rows_in_view`:

1. Start from `fixture()`. Add 400 local branches at main's commit (`head(&work)`).
   Write them as `.git/packed-refs` in one file write:
   `# pack-refs with: peeled fully-peeled sorted`, then `<sha> refs/heads/many-000` up
   to `many-399`, sorted. The fixture has no packed-refs file; assert that before
   writing. Don't spawn git 400 times.
2. `open`, then `open_menu`. `lines()` lists every branch, all 400 `many-*` rows
   included. The row model is unchanged.
3. `cx.debug_bounds("git-branches-row:0")` is `Some`: the top of the menu is drawn.
4. Let `last = lines().len() - 1`. Assert
   `assert_eq!(cx.debug_bounds(format!("git-branches-row:{last}").leak()), None)`, and
   the same for a middle row, for example `last / 2`. Rows out of view aren't drawn.
   This assertion fails at base, where every row is painted. Use `assert_eq!` so the
   panic text starts with "assertion".
5. `keys("up", cx)`, which wraps to the last row. `highlighted()` is the last line, and
   after `draw`, `git-branches-row:{last}` has bounds. A highlighted row scrolls into
   view.

The test uses only the base API: `BranchMenu::lines`, `highlighted_line`, the
`git-branches-row:{ix}` debug selectors and `VisualTestContext::debug_bounds`. No
timing budget: the row count is the deterministic proxy for the stall.

## Implementation notes (worker)

Name the virtualised list you used and the existing code you followed. Give the before
and after time of the first frame after opening the menu on this repository, if you
measure it, for example with `--perf` or a log of `window.draw` duration. A measurement
isn't required.

- **List used:** `gpui::list` with a `ListState`, following
  `settings_editor.rs` (the `list(..)` + `cx.processor` render, and a `canvas`
  after the list that settles state once it is laid out). Reused: `render_row`,
  `PopupMenu`, and the test helpers in `tests/git_branch_menu.rs`.
- **Row heights were not what this spec says.** The old flex column squeezed
  rows before it scrolled: 24/22 px only while the list fits, about 19 px for
  the 28-row fixture (the existing tests click rows 24-26, which are only
  visible because of that), and 18 px (the text's height) on a long list. To
  keep the look, lists of up to 40 rows (`VIRTUAL_ROWS`) keep the old `div`
  and `ScrollHandle`; longer ones use the list, with rows at their content's
  height and the box at `MAX_ROWS_HEIGHT`. The one difference: on a long list
  the old squeeze also shrank the separator's 1 px line to nothing; it now
  shows.
- GPUI forgets height hints at a list's first layout, and unbuilt rows then
  count as 0 px, so Up-wrap stopped short of the last row. The hints are
  applied after layout.
- After a fold or a new search the highlighted row is revealed once the rows
  are laid out (`reveal`, `after_layout`): the long list doesn't know where
  they are before that, and a `ScrollHandle` ignores `scroll_to_item` until
  its `div` has been drawn once.
- In the long list a branch's open actions close once the wheel scrolls its row
  out of view, since the row is no longer drawn. This is checked after layout: the
  visible range GPUI hands a scroll handler is from before the scroll.
- **Audit scene:** `branch_menu` dark and light rendered before and after: the
  menu looks the same (the images differ in the status bar's progress text).
  Its probes at (450, 81) and (450, 105) fail on the base too: they assume 24 px
  rows. Not changed here (out of scope); worth a follow-up.
- First-frame time was not measured.
