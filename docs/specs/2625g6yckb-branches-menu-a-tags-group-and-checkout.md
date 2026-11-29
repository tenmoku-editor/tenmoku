---
task_uid: "01m8hqkek74arbga2625g6yckb"
task: "T2198"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-git Repo::tags() lists each tag's name, peeled commit, time and subject, newest first, in one call; checkout_detached(rev, force) refuses over local changes as switch does (tests/tags.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "A collapsible, searchable Tags group below Remote; rows show Tag icon, name, subject and age, with Checkout (detached), New Branch from and Merge actions"
    required: true
    manual: false
  - id: "C3"
    text: "Checkout Tag or Revision… after New Branch… asks for a revision, checks it out detached with a toast, and shows git's refusal in the prompt"
    required: true
    manual: false
---

# Branches menu: a Tags group and Checkout Tag or Revision…, with fe-git tags() and detached checkout

The user: "Their branch view is quite a bit more refined than ours. Don't copy it outright by maybe we can take some inspiration." (JetBrains' branches popup has a Tags group and Checkout Tag or Revision…)

# Branches menu: a Tags group and Checkout Tag or Revision…

## Today (main)
fe-git lists branches (`Repo::branches`, refs.rs) but no tags. `BranchRef` is
Local or Remote, and `switch_to` always lands on a branch. The branches menu
(git_branch_menu.rs) has Recent, Local and Remote groups, collapsible after the
previous card.

## What to do
- **fe-git.** `Repo::tags()`: each tag's short name, the commit it peels to,
  its committer time and subject, newest first, in one `for-each-ref` call.
  `Repo::checkout_detached(rev, force)` switches HEAD to a commit, detached,
  with the same local-changes refusal as `switch`.
- **Tags group.** Below Remote, collapsible like the others. Search matches it.
  A row shows a `Tag` icon, the name, the subject and the age. Its › actions
  are Checkout (detached), New Branch from 'tag'…, and Merge 'tag' into
  'current'.
- **Checkout Tag or Revision…** A new action after New Branch…, icon `Tag`. It
  asks for a revision in the same name prompt the branch actions use, checks
  it out detached, and says so in a toast. A revision git can't resolve shows
  the prompt's error line.

## Tests
New `crates/fe-git/tests/tags.rs` for `tags()` and `checkout_detached`. New
`crates/fe-workbench/src/tests/git_branch_menu_tags.rs`, declared from
git_branch_menu.rs with `#[path]`, for the group, its actions and the prompt.
Attach a screenshot of the menu with tags, from the audit branch_menu scene.

## Implementation notes

- **fe-git.** `Repo::tags()` reads `refs/tags` in one `for-each-ref`
  call: a lightweight tag's own fields, an annotated tag's `*` (peeled once)
  fields. git 2.42 has no `**`, so a tag of a tag is peeled the rest of the way
  in process with gix, with no second git process. A tag of a tree or a blob is
  left out. Names come from `%(refname)` less `refs/tags/`, not
  `%(refname:short)`, which turns into `tags/x` when a branch has the same
  name. `checkout_detached` is `git switch --detach [--discard-changes]
  --end-of-options <rev>`, so a revision like `--discard-changes` can't become
  an option. Local changes get `run_switch`'s `WouldOverwrite` handling. What
  git says of a bad revision comes back as `Failed`.
  `stash_and_checkout_detached` backs the overwrite question's Stash and
  Checkout button. It resolves the revision to a commit before stashing and
  checks that commit out, so a revision the stash moves (`stash@{0}`) still
  means what was asked for.
- **Reused, not copied.** `BranchRef` gains a `Tag` kind, so the existing
  `create_branch_at`, `merge_into_current` and `switch_to` (detached for a
  tag), and the workbench's `Target`/`Switch`/`run_switch`, `NameFor::From`
  and `start_merge`, take tags as they are. The revision prompt is the
  existing `NamePicker`, with `NameFor::Revision` added. It reopens with the
  typed text and git's refusal as its status line (`ask_name`, which
  `ask_branch_name` now calls), unless a modal has shown while the checkout
  ran. In that case a toast says it and the newer prompt keeps its text. The
  watch is `list_branches`' own, factored out as `watch_modals`. Tag rows share the branch rows' summary, age,
  chevron and submenu tail (`ref_row_tail`, factored out of `render_branch`).
  Tags load with the branches in `list_branches`, for the menu only.
- **Tests.** The spec asks for `git_branch_menu_tags.rs` declared from
  `git_branch_menu.rs`. It's declared from `src/tests/git_branch_menu.rs`
  with `#[path]`, as `git_branch_menu_look.rs` is, so it reuses that file's
  fixture and helpers through `super::` and copies none of them. Its private
  module sits under `tests/mod.rs`, which isn't in scope, so the src file
  couldn't reach them. The new action row changed five existing menu tests
  that pin the whole row list. The only change in each is that row.
- **Screenshot.** The audit `branch_menu` scene's repository has two tags,
  `v0.1.0` annotated and `v0.2.0` lightweight.
- **Follow-up: a shared fe-git test git runner.** `crates/fe-git/tests/tags.rs:12`
  (`git_at`, dated, config shut out) copies a pattern every fe-git test
  binary repeats, because the crate has no test support module: 38 `fn git`
  runners, among them `branches.rs:10`, `switch_branch.rs:9`,
  `branch_ops_merge.rs:10`, `stash.rs:9`, `file_log_merges.rs:37`,
  `commit.rs:15` and `remote.rs:16`, and the dated ones in `blame.rs`,
  `file_log.rs`, `file_log_paths.rs`, `commit_filter.rs` and
  `commit_log.rs`. The workbench's `src/tests/git_branch_menu.rs:37`
  (`git_at`) is the same runner in another crate. A
  `crates/fe-git/tests/support/mod.rs` with a dated, configurable runner,
  with the binaries moved onto it, is a card of its own: it's out of this
  card's scope and touches every fe-git test file.
