---
task_uid: "01m8hqkdvf96xt452xmrhyk0tx"
task: "T2197"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Search placeholder Search branches and actions; filtering unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "Action rows have 14 px list.icon icons: Update ArrowDownLeft, Commit GitCommitVertical, Push ArrowUpRight, Fetch ArrowDownToDot, New Branch Plus"
    required: true
    manual: false
  - id: "C3"
    text: "Each action row shows its command's key from the live keymap through kiln-shell KeyHints, right-aligned in text.faint and in its MenuEntry shortcut; a key bound at runtime appears; no default bindings added"
    required: true
    manual: false
  - id: "C4"
    text: "Branch rows draw crate::git::sync_arrows in place of the ↑↓ text, and a local branch's upstream muted, right-aligned before the age; the summary gives way first; the accessible description is unchanged"
    required: true
    manual: false
  - id: "C5"
    text: "Recent, Local, Remote and each remote's title fold by click or Left/Right, remembered per window for the session; search still finds rows in folded groups"
    required: true
    manual: false
  - id: "C6"
    text: "Before/after screenshots of the open menu, dark and light, from the audit branch_menu scene (manual)"
    required: true
    manual: false
---

# Branches menu: action icons and live-keymap keys, sync arrows and muted upstream on branch rows, collapsible groups, search over branches and actions

The user: "Their branch view is quite a bit more refined than ours. Don't copy it outright by maybe we can take some inspiration." (about JetBrains' Git branches popup)

# Branches menu: action icons and keys, sync arrows and upstream on rows, collapsible groups

## Today (main, `crates/fe-workbench/src/git_branch_menu.rs`)
`git.branches_menu`, opened from the title bar's branch widget and modelled on
JetBrains' popup already. Its state is two kiln `PopupMenu`s (T2155): the rows,
and a branch's actions. Its rows are drawn by `item()` and `render_branch()`.
It has a focused `Search branches` field that filters actions by title and
branches by name. Then the actions, as bare text with no icon and no key
(`MenuEntry::Item { shortcut: None }`): Update Project, Commit…, Push (Publish
Branch with no upstream), Fetch, New Branch…. Then Recent (5 from the reflog),
Local and Remote (under each remote), with fixed titles. Each branch row has a
check on the current branch, the name, muted `↑2 ↓1` text (`branch_counts` →
`git::sync_counts`), the tip's summary, its age and a › that opens the branch's
actions (Checkout, New Branch from, Merge, Rename, Delete; Push/Pull/Update on
the current one). There are no tags, and no upstream is shown on a row.

## What to do (inspired by, not a copy of, JetBrains)
1. **Search over both.** Placeholder `Search branches and actions`. Filtering
   is unchanged (it already matches both).
2. **Action icons.** A 14 px `list.icon` icon in each action row's leading
   slot. Update Project: `ArrowDownLeft`. Push: `ArrowUpRight` (both added by
   the title-bar card). Commit…: `GitCommitVertical`. Fetch: `ArrowDownToDot`.
   New Branch…: `Plus`. Branch rows keep the check column, so names align.
3. **Keys from the live keymap.** Each action row shows, right-aligned and in
   `text.faint`, the key that runs its command in the workbench's context.
   Look it up through kiln-shell `KeyHints` (as `pane_toolbar::shortcut` and
   git_panel do), read each time the menu is drawn so it follows reloads. Put
   the same key in the `MenuEntry` shortcut for assistive technology. No
   default keys exist today for git.update_project, git.push, git.fetch or
   git.create_branch, so the column is empty until a user binds one. Adding
   default bindings is a separate keymap card; don't add them here.
4. **Rows: arrows and upstream.** Replace the `↑2 ↓1` text with the title
   bar's `crate::git::sync_arrows` (outgoing `vcs.added`, incoming
   `vcs.modified`, `99+` cap), and remove `branch_counts`' text drawing. A local
   branch with an upstream shows it (`origin/main`) muted, right-aligned before
   the age. The summary is what gives way first. Keep the accessible
   description's counts text as today.
5. **Collapsible groups.** Recent, Local, Remote and each remote's title take a
   chevron (`list.chevron`) and fold on click, or with Left/Right on the title.
   Folding is remembered for the session, per window. Folded groups still
   search: typing shows matches inside them.

Out of scope, possible follow-ups: a Tags group and Checkout Tag or Revision…
(the next card); the gear's options (show actions in search results, group by
directory, show recent branches, show tags, restore popup size); default keys
for the git actions.

## Tests
New file `crates/fe-workbench/src/tests/git_branch_menu_look.rs`, declared from
git_branch_menu.rs with `#[path]` (not src/tests/mod.rs). Cover: icons and
their order; a key bound at runtime shows up in its action row, and in its
entry's shortcut; arrows and upstream on a row ahead/behind; folding and
search inside a folded group. Existing git_branch_menu tests pass, or are
updated in place where a row's text drawing changed.

## Goldens and evidence
No golden draws the menu. The audit scene `audit/branch_menu.rs` does, so run it
and attach a before/after screenshot of the open menu, dark and light, on a repo
with a branch ahead and behind. Regenerate and name any golden that moves.

## Implementation notes

- **Reused:** `crate::git::sync_arrows` (title bar, T2195) for the rows'
  arrows; kiln-shell `KeyHints::in_contexts(&[crate::KEY_CONTEXT]).label`
  for the keys, as `setup_wizard::shortcut` does (chords too, not only
  single keys); the `Icon::ChevronDown`/`ChevronRight` pair in
  `list.chevron` for the titles. No shared disclosure-row component exists
  (kiln-ui `tree_row.rs` and kiln-shell `view_stack.rs` each draw their own
  rotated chevron), so the title row is drawn in `render_group`.
- **Commit…'s key** is `git.show_changes`' (`dock::source_control::SIDEBAR
  .show_command`), the command its row runs, so it shows the default
  ctrl-shift-g today. New Branch… looks up `git.create_branch`.
- **Keys follow reloads:** `render` rebuilds the rows' `MenuEntry`s
  (`refresh_keys`) when a key changed, keeping the highlight, and the drawn
  key is read from the entry, so the two can't differ.
- **Group titles take the highlight** now (Left/Right on a title needs it):
  Up and Down stop on them, Enter or a click folds and unfolds. Existing
  tests updated in place for that: `keyboard_navigation_and_escape`'s Down
  sequence and the `down_to` helper's count. While a search is on, every
  group shows its matches (chevron down) and folding is a no-op, so the
  remembered state isn't changed invisibly.
- **Remembered per window:** a `Folded` gpui global keyed by the window's
  `WeakEntity<Workbench>`, closed windows' entries dropped on the next write.
  Kept in git_branch_menu.rs so no workbench field (out of scope) was added.
- **Upstream** is a local branch's `upstream` name, muted, after the
  summary (flex_1, gives way first), before the age; it truncates only once
  the summary has none left. The accessible description keeps `↑2 ↓1`
  (`branch_counts`); only its text drawing went.
- **Audit scene:** `audit/branch_menu.rs` got a `setup` giving the demo an
  origin main is 1 ahead of and 1 behind, two more branches, and checkout
  reflog entries (via `symbolic-ref -m`) so Recent shows, without touching
  the scene's dirty working tree. Its probes are unchanged.
- **Round 1 (codex F1):** an action row's key is now its accessible
  description too (`States::description`), and
  `a_key_bound_at_runtime_shows_in_its_action_row` checks the recorded node
  after a bind, a rebind and an unbind.
- **Round 1 (codex F2):** the look test no longer copies the
  default-plus-user keymap builder (`src/tests/activity_rail.rs:224`, and 20+
  more across fe-gpui and fe-keymap tests): it sets a keymap of the user
  layer alone. A shared builder belongs in fe-keymap test support, out of
  scope here; the lead kept it as a follow-up. The audit git runner the
  scene's setup copied is now one, `audit_scenes::git(dir, args, date)`
  (`audit_scenes.rs` added to scope by the lead), used by `git_history`
  and the branch_menu scene; the scene's captures are byte-identical.
