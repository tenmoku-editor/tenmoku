---
task_uid: "01m91wef6a5sdq4vm6fqx61fv6"
task: "T2364"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "F13: cleanup never removes a worktree whose creation finished but isn't installed yet; a deterministic test runs cleanup between git finishing and worktree_made"
    required: true
    manual: false
  - id: "C2"
    text: "F2: the cleanup intent is persisted before git starts and creation is refused if it can't be; the trust-revocation test closes the window and a new owner cleans up from the persisted record"
    required: true
    manual: false
  - id: "C3"
    text: "F14: a failed creation stays queued for cleanup until git's worktree list shows it absent or removal succeeds; a test with a failing post-checkout hook covers it"
    required: true
    manual: false
---

# Follow-ups from review of T1812: lane worktree cleanup races (F13, F2, F14)

The user approved T1812's merge on 12-05 with a findings override for three open review findings (round 3, codex). They are about cleanup of a lane worktree when its creation races with something else. Nothing creates worktree lanes in the app yet; T1813 (New agent terminal) and T1792 (Claude Agent) will, so this lands before T1813.

- F13 high crates/fe-workbench/src/lane_worktree.rs:1358: cleanup can delete a successfully created worktree before its completion is installed. The Making guard drops when the background task finishes, while the worktree is still in `cleared` until `worktree_made` runs. A lane save in that window schedules removal; `worktree_made` then installs the same worktree without checking the removal job, and can return a path that cleanup deletes.
  fix: protect a creation through the completion handoff, excluding requests still awaiting installation from cleanup. Add a deterministic test that runs cleanup after git finishes but before `worktree_made` installs the result.
- F2 high crates/fe-workbench/src/lane_worktree.rs:974: a cancelled creation has no durable cleanup. Adding the pending entry only notifies an observer; git starts without waiting for the record write. If trust is revoked after creation starts but before the queued save runs, `RecordWorker::save` drops that save (its token is invalid), and `renew` keeps the entry only in memory, so closing the window loses it and the next owner can't find the orphan. The trust-revocation test checks only the in-memory cleanup list.
  fix: persist the cleanup intent before starting git (wait for the write's completion or error), and refuse the creation if it can't be persisted. Extend the trust-revocation test to close the window and check cleanup from the persisted record under a new owner.
- F14 medium crates/fe-workbench/src/lane_worktree.rs:1049: every creation error drops the cleanup record on the assumption that git created nothing. `git worktree add` runs post-checkout after creating the worktree; a failing hook returns an error with the checkout and its registration in place, and the lane forgets it for good.
  fix: keep a failed creation queued for cleanup until git's worktree list confirms it is absent or removal succeeds. Add a test with a failing post-checkout hook.

Full findings: `rgt review show T1812`. Keep T1812's other behaviour and tests as they are.

## Implementation notes

- F13: the `Making` guard goes with git's result from the background task to
  `worktree_made`, and drops only once the worktree is the lane's or left to
  remove; cleanup then runs for the latter.
- F2: `RecordWorker::persist` (sharing `queue_save` with `save`) writes the
  record in its turn and answers. `worktree_recorded` starts git only on
  success, and only while the request is still awaited. A failed write refuses
  the creation (`MadeError::Refused`) and drops the entry, as git never ran.
- F14: a creation error no longer drops the entry; the existing
  `LaneWorktree::clear` retries it until removed or unlisted. This includes a
  folder that isn't a repository: nothing can list it, so its entry stays and
  is retried at each save.
- Reused: `Making`, `Jobs::cleared`, `clear_lane_worktrees`, the record
  worker's queue, and the `lane_record_tests` window helpers. The trust test
  and new tests share `run_until_made`, `worktree_dir` and `outcome`
  (`lane_worktree_tests.rs`).
- Some `lane_record_tests` restart tests flake under a parallel
  `cargo test --lib lane_` run on a loaded machine, on base 1278424 too
  (e.g. `a_save_queued_when_the_owner_closes_runs_before_the_lock_is_given_back`);
  all 145 filtered tests pass with `--test-threads=1`.
