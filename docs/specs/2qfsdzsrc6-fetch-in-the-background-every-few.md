---
task_uid: "01m8jseysfn4t5482qfsdzsrc6"
task: "T479"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "git.auto_fetch (default true) and git.auto_fetch_minutes (default 3, 1-60) in [git], schema, template, catalogue and Settings UI; a change applies without restart (auto_fetch_setting.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "With it on, a commit pushed to origin by another clone shows as behind in the title bar after one interval, git read again as after a manual fetch; with it off, nothing fetches"
    required: true
    manual: false
  - id: "C3"
    text: "Silent and never prompting: a Repo with no askpass, no toasts, Runs or dialogs; failures logged once per backoff step"
    required: true
    manual: false
  - id: "C4"
    text: "Backoff: each failure doubles the wait up to 30 min and a success resets it; an auth failure stops it for that repo until a manual remote command succeeds; fetches only while the app is active, once on reactivation after a longer absence"
    required: true
    manual: false
  - id: "C5"
    text: "Never in the way: one loop per repository across windows; a tick skips while a manual remote command runs; a manual Fetch/Pull/Push during a background fetch isn't refused with ALREADY_RUNNING, and the Changes panel buttons stay on"
    required: true
    manual: false
---

# Fetch in the background every few minutes (git.auto_fetch, on by default): silent, never prompting, backing off on failure, ahead/behind updated after (Mac T2196)

The user: "Let's do something similar to jetbrains for showing if we're behind ahead of origin. It periodically automatically does fetches I believe."

# Fetch in the background every few minutes, so ahead/behind stays current

## Today (main)
Nothing fetches unasked. `git.fetch`, `git.update_project`, pull and push
(`crates/fe-workbench/src/git_remote.rs`) run only from a command, the Changes
panel's buttons or the branches menu. Each shows a toast. One runs at a time per
repository (`is_busy`, `ALREADY_RUNNING`), and git is read again afterwards. So
the title bar's ahead/behind counts are as of the last manual fetch.
`fe_git::Repo::fetch(prune)` fetches the upstream's remote (else `origin`). A
`Repo` with no askpass (`set_askpass(None)`) never prompts: `GIT_ASKPASS=""`,
`GCM_INTERACTIVE=never`, ssh `BatchMode=yes` (fe-git remote.rs). `[git]` in
fe-config's settings.rs holds only `pre_commit_checks`.

## What to do
- **Settings.** `git.auto_fetch` (bool, default true) and
  `git.auto_fetch_minutes` (u32, default 3 as VS Code's 180 s, range 1-60) in
  `GitSettings`. Add them to the schema, the template, the catalogue
  (settings.ftl, settings-template.ftl, the qps-ploc fixture) and the Settings
  UI label. Changing them takes effect without a restart.
- **Loop.** A new `crates/fe-workbench/src/git_auto_fetch.rs`, declared from
  `git_commands.rs` beside `git_remote`. For a window whose root is in a
  repository with a remote, it fetches every interval in the background. One
  loop per repository across windows and worktrees, keyed the way `git_remote`
  keys its lock. It fetches while the app is active. After the app has been
  inactive, or the machine has slept, longer than the interval, it fetches once
  on reactivation instead of catching up. No pruning beyond the repository's
  `fetch.prune`.
- **Silent and never prompting.** A `Repo` with no askpass. No toasts, no
  Runs, no askpass dialog. Each failure goes to tenmoku.log at most once per
  backoff step.
- **Backoff, offline.** A failed fetch doubles the wait, from the interval up
  to 30 minutes, and a success resets it. An auth failure (`RemoteError::Auth`)
  stops the loop for that repository until a manual fetch, pull or push
  succeeds there. A network failure is what "offline" looks like: it backs off
  and never retries in a tight loop.
- **Never in the way.** A tick skips while a manual remote command runs there
  (`is_busy`). A manual command asked for while a background fetch runs isn't
  refused with `ALREADY_RUNNING`: it waits for it or runs after it, the
  worker's choice, stated in the handover. The Changes panel's buttons don't
  turn off for a background fetch.
- **Afterwards.** On success, git is read again as after a manual fetch, so
  the title bar, the branches menu and the Changes panel show the new
  ahead/behind.

## Tests
New file `crates/fe-workbench/src/tests/git_auto_fetch.rs`, declared from
`git_auto_fetch.rs` with `#[path]`. Use a real local bare repository as
`origin` and drive time with the test executor's clock. Cover: a commit pushed
to origin by another clone shows as behind after one interval; the setting off
means no fetch; backoff after failures, then reset; no fetch while a manual one
runs; an auth failure stops the loop. fe-config: new
`crates/fe-config/tests/auto_fetch_setting.rs` for the defaults and the range.
Linux-ok: nothing here is macOS-only.

## Implementation notes

- `crates/fe-workbench/src/git_auto_fetch.rs` keeps one loop per repository
  (by `git_remote::repository`, the shared git directory), in an app global.
  Each `GitState` whose refresh finds a repository holds a `Watch` on it,
  dropped when the root's replaced, the repository changes or the window
  closes. A loop with no watch left stops once a fetch it's running has
  landed: it's kept meanwhile, so a manual command in a window reopened on
  it still waits, and each fetch carries a number its landing must match.
- Each tick fetches every remote the loop's worktrees track (`git.fetch` in
  each, via the new `Repo::fetch_remote`), each remote once. An auth failure
  on any stops the loop; another failure backs it off. If any remote was
  fetched, every window into the repository reads git again, whatever else
  failed.
- The first fetch is one interval after the loop starts (not at launch), then
  one interval after the last ended, by the app's clock or the wall clock,
  whichever says longer, looked at again at least every minute, so a fetch
  due during a sleep runs within a minute of waking. "The app is active" is
  one window's `is_window_active()` (the system's focus), not
  `active_window()`, which on macOS is the main window. A fetch due while it
  isn't waits, and any workbench window becoming active fetches once.
- Settings are each window's: fastedit's `give` (main.rs) hands every window
  its root's settings through `Workbench::settings_given`
  (workbench_root.rs), also when they're what it had (`reload_settings`
  isn't called then), so another root's change never reaches it;
  `reload_settings` hands them on too. A window not given any yet has the
  app's (`kiln::GlobalSettings`, observed). A repository open in several
  windows fetches if one says to, at the shortest of their intervals.
  main.rs and workbench_root.rs are scope expansions.
- A manual command asked for during a background fetch **waits for it**, then
  runs (`git_auto_fetch::in_flight`, awaited before git in `start_remote`),
  released only after the background result has landed, so the manual one's
  outcome has the last word. Once any manual remote command ends, the next
  background fetch is an interval later; one that succeeded clears an auth
  stop and the backoff.
- Never prompting, with a user's own ssh command (`core.sshCommand`,
  `GIT_SSH_COMMAND`, `GIT_SSH`), which may not take `-o BatchMode=yes`:
  fe-git's no-askpass path now sets `SSH_ASKPASS_REQUIRE=never` and starts
  git in a session of its own (`setsid`), with no terminal to prompt on
  (fe-git `cli.rs`/`remote.rs`, a scope expansion).
- No remote (`RemoteError::NoRemote`) or no repository is not a failure: no
  backoff, no log. A failure is logged when the wait it sets differs from the
  last logged, whatever its message: once per backoff step, not again at the
  30-minute cap; a success resets it.
- Not covered by a test: macOS keeping a main window while another app is in
  front. The gpui test platform can't keep `active_window()` while a window
  is inactive, so the tests cover `is_window_active()` going false and true.
