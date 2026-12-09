---
task_uid: "01m9ce29zzmar7cjezwwmnhxwc"
task: "T881"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-git test pull_request_refs passes: fetching PR 7 from a bare origin writes refs/tenmoku/pr/7/head and /base, merge_base is the fork point, HEAD, index and working tree are unchanged; a successful fetch leaves an absent FETCH_HEAD absent and an existing FETCH_HEAD byte-identical; a moved PR ref is force-updated; a missing PR fails with RemoteError::Failed; delete_pull_request_refs removes only that namespace"
    required: true
    manual: false
  - id: "C2"
    text: "fe-git test range_files passes: range_files and range_stats over two commits with a rename, an add and a delete match git diff -M --numstat"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-git passes with the commit_log, commit_stats and remote tests unchanged"
    required: true
    manual: false
---

# fe-git: fetch a pull request's head and base into refs/tenmoku/pr/<n> without checking out, their merge base, and base..head's files and line counts with renames (Mac T2416)

# fe-git: fetch a pull request's head and base into private refs, its merge base, and a range's files and line counts

Part 2 of GitHub pull requests (phase 1). To show a pull request's diff
without checking anything out, fe-git fetches `refs/pull/<n>/head` and the
base branch into a private ref namespace, finds their merge base (the left
side GitHub's Files changed uses), and lists base..head's files and counts
with renames, as it already does for one commit. Nothing checks out, so no
code from the pull request (a fork's included) runs. No caller yet; card 05
uses it.

## What to build

- `remote.rs`: `Repo::fetch_pull_request(&self, remote: &str, number: u32,
  base_branch: &str) -> Result<PullRefs, RemoteError>` running, through
  `run_remote` (so the askpass and credential-helper path, `askpass.rs`
  `config_args`, applies as it does for `fetch`, `remote.rs:120`):
  `git fetch -q --no-tags --no-write-fetch-head --end-of-options <remote>
  +refs/pull/<n>/head:refs/tenmoku/pr/<n>/head
  +refs/heads/<base>:refs/tenmoku/pr/<n>/base`. Refuse a `base_branch` that
  isn't a valid ref component sequence. `PullRefs { head, base, merge_base }`
  (full oids). A missing `refs/pull/<n>/head` is `RemoteError::Failed` with
  git's message.
- `Repo::merge_base(&self, a, b) -> Result<Option<String>, GitError>`.
- `Repo::delete_pull_request_refs(&self, number)`: deletes the namespace
  through `delete_namespace` (`worktree.rs:476`).
- The namespace is a `RefNamespace` (`worktree.rs:57`), `refs/tenmoku/pr/<n>`,
  not a new ref-name helper.
- `commit_log.rs` / `commit_stats.rs`: `Repo::range_files(from, to) ->
  Vec<CommitFile>` and `Repo::range_stats(from, to) -> CommitStats`, renames
  detected as `commit_files` (`commit_log.rs:346`) and `commit_stats`
  (`commit_stats.rs:44`) detect them. Factor the shared core so
  `commit_files(c)` / `commit_stats(c)` are the range functions against the
  first parent (or the empty tree), not copies.
- Re-export from `lib.rs`; error text through `l10n/en-US/fe-git.ftl`.

## Precedent

0de72977a (fetch, pull, push through the git CLI with askpass; tests in
`crates/fe-git/tests/remote.rs` against a local bare repository).

## Tests (new files)

- `crates/fe-git/tests/pull_request_refs.rs`: a bare "origin" with
  `refs/pull/7/head` made by `update-ref` (as GitHub serves them) and a
  `main`; a clone fetches PR 7: both private refs exist, `merge_base` is the
  fork point, HEAD and the working tree are unchanged, no `FETCH_HEAD`; a
  second fetch after the PR ref moved updates it (forced); PR 8 (absent)
  fails with `RemoteError::Failed`; `delete_pull_request_refs(7)` removes
  both refs and nothing else under `refs/tenmoku`. Follow tests/remote.rs's
  child-process setup so git sees no global config.
- `crates/fe-git/tests/range_files.rs`: base..head across two commits with a
  rename, an add and a delete: `range_files` and `range_stats` agree with
  `git diff -M --numstat`; `commit_files`/`commit_stats` tests unchanged.

## Implementation notes

The `git`/`run_git` helpers are copied per test file in fe-git today
(tests/remote.rs:16-40 and others); if you copy them again, record the copies
here for a follow-up into a shared `tests/support` module.

## Lead decision (rev 2)

Round 3's F2 (medium) is a test gap, not a design question: the successful
fetch test checks that an existing FETCH_HEAD is kept, but no longer that a
successful fetch leaves an absent FETCH_HEAD absent. C1 now names both
cases. Add the absent case (a fresh clone with no FETCH_HEAD, fetch PR 7,
FETCH_HEAD still absent) next to the existing one; change nothing else.

## Implementation notes

The `git`/`run_git` helpers are copied per test file in fe-git today
(tests/remote.rs:16-40 and others); if you copy them again, record the copies
here for a follow-up into a shared `tests/support` module.

### Worker notes (T881)

- Reused: `run_remote`/`outcome` (remote.rs), `RefNamespace`,
  `delete_namespace` and `resolve_commit` (worktree.rs, now `pub(crate)`),
  the `git-switch-invalid-name` message (so fe-git.ftl is unchanged).
- The fetch also passes `--no-recurse-submodules` (a pull request moving a
  submodule would otherwise fetch inside it) and `--refmap=` (so
  `origin/<base>`, which `--force-with-lease` trusts, doesn't move).
- `PullRefs::merge_base` is an `Option`: unrelated histories and shallow
  clones can have none.
- `commit_stats` now runs `diff-tree`, as `commit_files` does, with the first
  parent from `rev-list` so a shallow clone's oldest commit stays a root. An
  unknown revision is now `GitError::Gix` ("no commit"), not `Command`.
- Copied test helpers, for a shared `crates/fe-git/tests/support`:
  `git`/`run_git`/`commit`/`open`/`rev`/`has_ref`/`isolated`
  (tests/remote.rs:16, tests/pull_request_refs.rs:15) and `git`/`commit`
  (tests/commit_stats.rs:10, tests/range_files.rs:9).
