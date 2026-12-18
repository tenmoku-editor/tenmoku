---
task_uid: "01m9f4fb4qmcg09j6w3w8acpfn"
task: "T898"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests::pull_request_diff passes: opening PR 3 fetches it and shows only the PR's files against the merge base (not main's later change), titled #3 … (2 files); HEAD, index and working tree are unchanged and an installed post-checkout hook never runs; opening it again focuses the same tab"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests::pull_request_diff passes: a head that still differs from the API's after a second fetch shows the changed line with Refresh; a failed fetch shows its error; an untrusted root fetches nothing; closing the tab deletes refs/tenmoku/pr/3"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench commit_diff_tests and commit_diff_view_tests pass unchanged"
    required: true
    manual: false
---

# Open a pull request's changes in the editor: fetch its head and base without checking out and show merge-base..head in the multi-file diff tab, titled #123 Title (N files) (Mac T2419)

# Open a pull request's changes in the editor: fetch its head and base without checking out, and show merge-base..head as one scrolling diff titled #123 Title (N files)

Part 5 of GitHub pull requests (phase 1). Clicking a pull request in the
Pull Requests panel (card 04) opens its Files changed as the multi-file diff
tab the Graph already opens for a commit (`CommitDiffView`), against the
merge base of its base and head, which is what GitHub shows. The head and
base are fetched into private refs (card 02); nothing is checked out, so no
code from the pull request runs, a fork's included. The open pull request
(detail and review threads, card 01) is kept for card 07 to draw.

## What the user sees

- Click / Enter on a row: the tab opens at once saying `Fetching #123…`,
  then the sections fill in as `CommitDiffView` already reads them
  (lazily, near the viewport). Tab title `#123 Title (N files)`; asking
  again focuses the open tab (as `open_commit_diff` does for a commit).
- If the PR's head moved since it was listed (the fetched head isn't the
  API's `head_oid`), it fetches once more; still different → a line in the
  tab "This pull request changed; Refresh" with a Refresh button.
- Errors (fetch failed, credentials refused, `refs/pull` missing) show in
  the tab as `CommitDiff`'s listing error does.
- The row menu keeps Open on GitHub. Closing the tab deletes the PR's
  private refs (`delete_pull_request_refs`).

## What to build

- `crates/fe-workbench/src/pull_request.rs`: `OpenPullRequest` (per
  workbench, an `Entity`): `RepoId`, number, `fe_forge::PullRequest` once
  read, `PullRefs` once fetched, state `Fetching | Ready | Failed(String)`,
  events when threads change. It reads the detail through fe-forge and runs
  `Repo::fetch_pull_request` off the main thread with the window's askpass
  (`git_askpass::askpass`, `git_askpass.rs:119`, set as
  `git_remote.rs:540` sets it), only while `GitTrust` holds.
- `commit_diff.rs`: a source for the model: `DiffSource::Commit(LogCommit)`
  (today's) or `DiffSource::Range { base, head, title }`; a range lists with
  `Repo::range_files` / `range_stats` (card 02) instead of `commit_files` /
  `commit_stats` (`commit_diff.rs:510-511`), and `read` (`:800-830`) reads
  the left at `base` and the right at `head` instead of parent / commit.
  Collapsed sections, viewport reads, trust (`trusted_now`) unchanged.
- `commit_diff_view.rs`: `is_of` / `tab_title` (`:1507`) for a range;
  `Workbench::open_pull_request_diff(repo, open_pr, window, cx)` beside
  `open_commit_diff` (`:1569`), reusing `commit_diff_tab` /
  `show_commit_diff_tab`.
- `pull_requests_panel.rs`: Enter / click opens the diff; Open on GitHub
  moves to the row menu only.

## Precedent

Multi-file commit diff: b51110d83 (model) and e0d09389d (view, opened from
the Graph). Fetch with askpass off the main thread: 333f33c89.

## Reuse

`CommitDiff` / `CommitDiffView` as they are (one view for commits and
ranges, not a second multi-file diff), `Repo::fetch_pull_request`,
`range_files`, `range_stats`, `git_askpass::askpass`, `GitTrust`.

## Tests (new files)

`crates/fe-workbench/src/tests/pull_request_diff.rs` (add to
`src/tests/mod.rs`): a bare origin with `refs/pull/3/head` (two commits off
`main`, `main` moved on after the fork point), fe-forge replies from a fake
transport:

- opening #3 fetches, then shows only the PR's files (not `main`'s later
  change), left = merge base, right = head, title `#3 … (2 files)`;
- HEAD, the index and the working tree are unchanged; no hook runs (a
  `post-checkout` hook that writes a file is installed and the file never
  appears);
- opening #3 again focuses the same tab;
- a head that differs from the API's after two fetches shows the changed
  line; a failed fetch shows the error;
- an untrusted root fetches nothing;
- closing the tab deletes `refs/tenmoku/pr/3/*`;
- `commit_diff_tests.rs` and `commit_diff_view_tests.rs` pass unchanged.

## Implementation notes

- Reused as they are: `CommitDiff` / `CommitDiffView` (one view for commits,
  folders and now ranges), `Repo::fetch_pull_request`, `range_files`,
  `range_stats`, `merge_base` (through `PullRefs`),
  `delete_pull_request_refs`, `git_askpass::askpass`, `GitTrust`,
  `ForgeTransport`, `find_commit_diff_tab` / `push_commit_diff_tab` /
  `show_commit_diff_tab`.
- `commit_diff.rs`: a third `Source::Range { range, title, trust }` beside
  `Commit` and `Folders` (the spec's `DiffSource`); its commits are `None`
  until fetched, the listing then `Waiting("Fetching #3…")` or `Failed`.
  Listing and reading go through one `Revs` (commit vs. range), so
  `commit_files`/`commit_stats` and `range_files`/`range_stats` share
  the same load, and `read` takes the range's left as the parent.
- `pull_request.rs`: `OpenPullRequest` owns the range's `CommitDiff` and
  is owned by the tab's view, so closing the tab releases it. Untrusted
  roots fail before GitHub is asked. Detail is read before the fetch (the
  fetch needs `base_ref` and the API's `head_oid`).
  `PullRequestEvent::Read` is emitted as the detail (threads) lands, for
  card 07. The module is declared from `commit_diff_view.rs` (under
  `workbench`), not `lib.rs`, so its fetches can use the tests' existing
  git-work gate (`git_stage::test_gate`, `Workbench::hold_git_work`).
- Which remote (review F1): the panel keeps the remote it found the
  repository by, with its fetch URL (`PullOrigin`), and the pull request
  is fetched from that remote only while its URL is still that one, checked
  before each fetch; otherwise the tab says the remote changed.
- Ref ownership (review F2, F3): `RefHolders`, a global keyed by the
  repository's shared git directory (`git_remote::repository`, so linked
  worktrees share an entry) and the number, records which open pull
  requests hold the refs and chains every fetch and deletion after the last
  one, whatever its outcome. A release queues a deletion that runs after
  any fetch under way and only if no pull request holds the refs by then;
  a queued fetch whose pull request closed meanwhile is skipped.
- The panel's token/401-retry loop became `pull_requests_panel::read_github`,
  used by the list and by the pull request's read, rather than a second
  copy.
- Tests: the panel tests' `FakeGitHub`, `fixture`, `source` and `serve`
  moved to `tests/fake_github.rs` for both test files (scope respecced to
  add it and `tests/pull_requests_panel.rs`, whose two Enter/click tests
  now expect the diff tab). Carried T895 F4 fixed: the panel tests use
  `super::ssh`.
- Follow-ups for the lead (shared home outside this scope):
  - Running a blocking git job with an askpass on a dedicated thread,
    answered through a oneshot, is now at
    `crates/fe-workbench/src/git_remote.rs:333` and
    `crates/fe-workbench/src/pull_request.rs:580` (`blocking`); a helper in
    `git_askpass.rs` could serve both.
  - Carried T895 F5 (the text badge, `pull_requests_panel.rs:240` and
    `problems_panel.rs:1067`) needs a kiln-ui text badge; untouched here.
