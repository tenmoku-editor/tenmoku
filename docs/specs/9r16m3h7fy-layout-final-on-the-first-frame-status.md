---
task_uid: "01m90nvy45bnxdgd9r16m3h7fy"
task: "T809"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-shell tests/status_slots.rs: an item whose text narrows keeps its widest width while its id and the active pane item stay, so no other item moves; changing the active item lets widths settle afresh. Known limit (T828): an A-\u003eB-\u003eA switch between two workbench renders keeps A's widths, since the active item is sampled at render"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests/layout_stability.rs: with an editor active, moving the caret from 1:1 to 10000:120 and back, and the selection item appearing and going, moves no status item other than by its first growth"
    required: true
    manual: false
  - id: "C3"
    text: "Same file: the language server item going from starting to ready to an error moves no other status item"
    required: true
    manual: false
  - id: "C4"
    text: "Same file: in a git repository, a project tree row with a long name has the same name bounds and truncation before and after set_git_statuses lands; outside a repository no badge column is reserved. Known limit (T828): a repository made or removed above the root with no statuses yet is seen only when its first statuses land. Known limit (T828): a .git/HEAD symlink is taken as a repository whatever its target, since FsHost has no read_link yet"
    required: true
    manual: false
  - id: "C5"
    text: "The tree row's reservation is opt-in (kiln-ui TreeRow), so kiln's gallery screenshots don't change"
    required: true
    manual: false
---

# Layout final on the first frame: status-bar items never shuffle as the caret moves or the language server starts, and project tree rows reserve the git badge column before status arrives (motion 5, T2119) (Mac T2287)

# Status-bar slots and tree badge column (T2119 motion 5)

Parent spec: T2119, rule 5: no tree reflow as git status arrives, no
status-bar items shuffling while the language server starts.

- **Status bar** (`kiln_shell::status`, kept by fe-workbench's `StatusBar`):
  remember each item's widest drawn width, by item id, while the active pane
  item stays; draw the item at least that wide. The cursor item ("Ln 10, Col 4")
  growing then shrinking no longer moves the language server item beside it.
  A new active item resets the widths.
- **Project tree**: kiln-ui's `TreeRow` gains an opt-in to reserve
  `BADGE_COLUMN` with no badge. The project panel turns it on when the root
  is a git repository, so a row's name and truncation don't change when
  `set_git_statuses` lands.

No audit scene in this card: the tests compare element bounds before and
after. T2122's first-frame audit check can come later.

## Implementation notes

- **kiln-shell** (`status.rs`): `status::StatusWidths`, a shared
  `Rc<RefCell<..>>` of widths by item id and the `ItemId` they were drawn
  for. `follow(active)` forgets them when the active item changes (or goes);
  `bar`/`entry` draw kiln-shell's existing `status_entry` in a slot
  (`status-slot:{id}`) with `min_w` the widest width yet, measured after
  layout with `on_children_prepainted`. `status_bar` and `StatusWidths::bar`
  share one private `frame` that partitions and builds kiln-ui's
  `StatusBarFrame`. An item absent from the bar keeps its width for when it
  comes back; the slot puts the entry at its start.
- **fe-workbench** (`status_bar.rs`): `StatusBar` keeps a `StatusWidths`,
  follows the item in `set_active_item` at each change (not as it renders,
  which vim's command line can skip, so A to B and back to A unseen still
  settles afresh; review F3) and draws every entry through it, including
  the left side when an operation's item is inserted. Review round 2 (F3)
  asked to follow at the event source, since the workbench calls
  `set_active_item` from `follow_active_editor` as it renders; that's
  `workbench_chrome.rs`/`pane.rs`, outside this card, and sampling at
  render is deliberate there (focusing an open tab doesn't notify). An
  A-to-B-to-A switch between two workbench renders draws no frame with B,
  so keeping A's widths moves nothing the user saw.
- **kiln-ui** (`tree_row.rs`): `TreeRow::reserve_badge(bool)`, off by
  default (so kiln's gallery is unchanged), draws the same
  `BADGE_GAP`/`BADGE_COLUMN` column the badge uses, empty, under
  `tree-badge-column:{label}`; the column builder is shared by both.
- **fe-workbench** (`project_panel.rs`): whether the root is in a git
  repository is found as the tree opens, off the main thread, by looking
  for `.git` in the root and its ancestors through the window's `FsHost` (so a
  remote root is asked of its host); `fe_git::Repo::discover` would open
  the repository with gix, locally only, and without the trust grant.
  A `.git` counts only as git's discovery takes it (review F2, rounds 1
  and 2): from the root up, the first `.git` file decides (a `gitdir:`
  file naming a git directory, else no repository: git stops there with
  an error); a `.git` folder counts if it's a git directory (a valid
  `HEAD`, `ref: refs/…` or a 40/64-hex id, and `objects` and `refs`, in
  the `commondir` it names for a linked worktree's), else the search goes
  on above. `repository_tests` checks twelve cases against
  `git rev-parse --is-inside-work-tree`. Membership is asked again
  (review F1) when a watcher batch touches the root's `.git` or the root,
  or is a rescan, and when statuses go empty while a repository was found;
  statuses landing while none was found set it at once, in the same frame
  as the badges (a repository made above the root, which the watcher
  doesn't see: the names move once then, as they must for a repository
  that didn't exist when the tree drew).
  Every row gets `reserve_badge(git_repo)`.
- The language server's item is the leftmost on the right side, which is
  anchored to the bar's right edge, so its text changing moves no other item
  by layout alone; `layout_stability.rs` drives it through a fake gopls
  (starting, ready with the item gone, then an error `window/showMessage`)
  and checks it. The caret test keeps gopls starting so its item sits left
  of the cursor's, where a narrowing cursor would move it; with the slots
  disabled it fails, as the tree test does without the reservation.
- After review round 2 (nwrs22), spec rev 2 made two Known limits, with
  follow-up T828: the A-to-B-to-A switch between workbench renders (C1)
  and a repository made or removed above the root before its first statuses
  (C4). F3 and F1's remainder are disputed on those grounds; F2 is fixed
  (`project_panel::repository_tests`).
- Review 5zp8ks (after the respec): F4, membership answers are ordered
  against statuses. Each ask (the tree's opening one, each recheck) takes a
  number, and statuses landing take one too and drop any ask still out, so
  only the newest ask's answer counts (`repository_found`). While statuses
  show, the root counts as in a repository whatever an answer says, so a
  badge never shows without the column.
  `a_repository_answer_asked_before_statuses_land_never_drops_the_column`
  covers both in-flight paths. F5: a `HEAD` symlink that resolves to
  nothing (git's symlink form on an unborn branch) counts, found through
  `FsHost::list_dir`. `FsHost` has no `read_link`, so git's check that the
  target is under `refs/` is left out; `repository_tests` checks the case
  against git.
- Review 6wjqj4: F6, an answer is taken unless a newer ask has been
  answered, or statuses have landed, since it was asked (`repo_settled`),
  not only when it's the newest ask. So the tree's own answer stands while
  a recheck started by empty statuses during the opening is still out,
  and the tree's first frame has it.
  `repository_tests::an_answer_stands_till_a_newer_one_lands` holds the
  recheck and lands the answers in both orders. F7 (a dangling `HEAD`
  symlink outside `refs/` also counts) needs a symlink's target through
  `FsHost`, which has no `read_link`; fe-host is outside this card.
- Spec rev 3 made F7 a C4 Known limit (T828: `FsHost::read_link`), and
  F7 is disputed on those grounds.
- Review fncws2: F8, the folders walked are those of the root resolved
  through `FsHost::canonicalize`, as git walks up from the working
  directory's real path. So a symlinked root into a repository has the
  column on its first frame, and one inside a repository that points out
  of it has none. Both cases are in `repository_tests` (checked against
  git) and in `a_symlinked_root_is_in_the_repository_its_target_is_in`
  (bounds before and after statuses).
