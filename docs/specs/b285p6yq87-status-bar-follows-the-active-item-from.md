---
task_uid: "01m94049yytna8ytb285p6yq87"
task: "T828"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "An A-\u003eB-\u003eA active-item switch between two workbench renders resets the status bar's widest widths, as a single switch does (test in tests/layout_stability_follow.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "A git repository created above the project root before any statuses land reserves the tree's badge column without names moving when statuses arrive. The hold is keyed on a frame having drawn the current column reservation (recorded per reservation when it renders), not on the in-memory git_repo flag: nonempty statuses wait until that frame has drawn, and held statuses count as repository evidence, so a negative discovery arriving while they are held does not clear the column. Deterministic tests cover discovery and statuses both arriving before a render, and a negative discovery arriving while statuses are held (review F1)"
    required: true
    manual: false
  - id: "C3"
    text: "A local root whose .git/HEAD is a symlink is a repository for the tree exactly when git takes it (target under refs/); a dangling HEAD symlink to another target reserves no badge column. FsHost::read_link defaults to Unsupported, and hosts without it keep today's rule"
    required: true
    manual: false
  - id: "C4"
    text: "The candidate's diff against main changes only this card's scope: no first-party plugin test edits (tests/first_party_*.rs) and no specs for other tasks such as T829 or T830 (review F2)"
    required: true
    manual: false
---

# Status bar follows the active item from pane events, the tree sees a repo created above its root before statuses land, and a symlink HEAD follows git's rule (follow-up of T809 F3/F1/F7, Mac T2287)

Follow-up of T809 (Mac T2287), review round 2 F3 and the F1 residual.

1. F3: the status bar follows the active item through workbench_chrome.rs `follow_active_editor`, which is sampled as the workbench renders, on purpose (focusing an open tab doesn't notify). An A->B->A switch between two workbench renders draws no frame with B, so T809 keeps A's widths. Follow the active item from its event source instead (Pane activation / items_changed in pane.rs, as T326 did for tab history), so every switch resets the widest-width memory.
2. F1 residual: a git repository created or removed *above* the project root, with no statuses yet, isn't seen, because the watcher covers only the root. So tree names move once when the first statuses land. Watch the discovered .git location, or recheck discovery when the first statuses land, so the badge column is reserved before that.
3. T809 round 2 F7: git takes a symlink HEAD only if its target starts with `refs/`, but FsHost has no read_link, so a dangling HEAD symlink to any other target (in a hand-made repo with objects/ and refs/) counts as a repository and the tree reserves the badge column. Add `FsHost::read_link` in crates/fe-host/src/lib.rs with a default that returns Unsupported; LocalFs implements it with std::fs::read_link in crates/fe-host/src/local.rs. The project panel's repository check uses it to apply git's rule, and remote hosts keep the default and fall back to today's rule. Test against what git itself decides.

Scope from the files named: crates/fe-workbench/src/workbench_chrome.rs, crates/fe-workbench/src/pane.rs, crates/fe-workbench/src/project_panel.rs, crates/fe-host/src/lib.rs, crates/fe-host/src/local.rs, and a new test file crates/fe-workbench/tests/layout_stability_follow.rs. Batch as follow-up of Mac T2287.

## Implementation notes

- **F3** (`pane.rs`, `workbench_chrome.rs`): the pane counts each time its
  active item becomes another (`Pane::note_switch`, from `note_activation`
  and `items_changed`; the landed-behind tab in `file_read` is restored, as
  no one saw it). The workbench's render asks `Pane::follow_switches` with
  the workspace's `changes()` (its active-pane count, kept as it happens), so
  an A->B->A of tabs or of panes between two renders is seen. The bar then
  gets `set_active_item(None)` and the item again, which resets its widths
  through the API it has. Not covered: the diff view's focused side, which
  is sampled from focus at render.
- **F1** (`project_panel.rs`): the watcher can't cover folders above the
  root, so the panel asks `in_git_repository` every `REPOSITORY_POLL` (2 s)
  while no statuses show, and an empty listing asks again whatever the
  state. A host that can't `stat` the root just now changes nothing.
- **F7** (`fe-host`, `project_panel.rs`): `FsHost::read_link`; `LocalFs`
  implements it, and the two wrappers every local window's host goes through
  (`LocalTreeFs` in fe-project's `fs_ops/host.rs`, `LocalProjectFs` in
  `search_replace.rs`) forward it, so those two files were added to the scope.
  Remote hosts keep the default and today's rule.
- Reused: `in_git_repository`/`repository_tests`' git oracle, `draw_refreshed`,
  `StatusItem`. Copied for lack of a shared test support module for
  `crates/fe-workbench/tests/`: `serially`, `workbench`, `git` and
  `long_name` from `layout_stability.rs` (lines 29, 66, 281, 275); a
  `tests/support/mod.rs` both files use would be the follow-up.

Review round 1 (F1): a repository made above the root changes nothing the
watcher sees, so the 2 s poll alone left a window. `apply_fs_changes` now asks
about the repository, before emitting the change that starts the status
refresh, whenever no statuses show. Residual: statuses with no earlier change
under the root or poll still bring the column with them (nothing signals the
repository before them).

Review round 2 (F1): discovery can't be ordered before statuses, so the first
statuses to land with no column reserved now reserve it and are held until the
frame that draws it (`git_held`, shown by a task `render` spawns). Replaces the
residual gap above: names move with the column, never as statuses land.

Review round 3 (F1): the hold is keyed on `column_drawn`, recorded as the
panel renders with `git_repo` and cleared when a reservation begins
(`reserve_column`). Held statuses count as repository evidence in
`repository_found`, so a negative answer can't clear the column under them.

Review round 4 (F3): each queued release carries the reservation count it was
queued for (`reservation`, bumped when the column is reserved or freed) and
publishes only if it still matches and that reservation has rendered.
