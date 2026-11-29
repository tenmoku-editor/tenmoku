---
task_uid: "01m8k75ps1q9mqm0dpmb10p1ep"
task: "T2234"
rev: 1
type: "bugfix"
complexity: "s"
---

# fe-lsp: a kill reaches a server that has left its process group

Follow-up of T2152 F1. Base: `84a7c242`.

## The bug

`LocalProcess` (`crates/fe-lsp/src/launcher.rs`) had one thread own the
`ProcessTree` and sit in `ProcessTree::wait`, while `kill()` signalled the
tree from anywhere through its `TreeHandle`. On Unix that handle sends
`SIGKILL` to the group whose id is the server's pid, and nothing else:

- a server that has left that group (`setpgid`) is not in it, so the signal
  reaches nothing - `kill(-pid)` returns `ESRCH` and is logged at most;
- the owning thread is in `waitid(P_PID, …, WEXITED | WNOWAIT)`, waiting for
  an exit that now only the server itself can bring about;
- so `exited()` never answers, and `Drop`, which kills and then waits for the
  reap, never returns. The hang is the editor's, on the thread that dropped
  the server.

`ProcessTree::kill` already handles this: after signalling the group it falls
back to `Child::kill`, the direct child - "a program that left its group
isn't reached by that, and would be waited for forever"
(`kiln/crates/kiln-core/src/platform/process_tree.rs:237`). Only the tree's
owner can call it, and the owner was blocked.

## The fix

Cancellation is routed to the owning thread instead of around it. On Unix:

- `LocalProcess::ask` is an `mpsc::Sender<TreeRequest>` in place of the
  `TreeHandle`, and `kill()` sends `TreeRequest::Kill`.
- The owning thread no longer waits for the server. It waits on the channel,
  and on either answer ends the whole tree and reaps it: `Exited` ->
  `ProcessTree::wait` (the exit has already happened, so this is the reap
  plus the kill of what the server left behind), `Kill` ->
  `ProcessTree::kill` at once, with its direct-child fallback. A channel
  with no senders left means nothing waits for this server any more, so that
  is a kill too.
- `watch_for_exit` is the new second thread: it blocks in rustix's
  `waitid(WaitId::Pid, EXITED | NOWAIT)` and sends `Exited`. `NOWAIT` leaves
  the exit for the tree to reap, exactly as kiln-core's own `wait_exited`
  does, so `ProcessTree` still owns reaping and the group's id stays the
  server's meanwhile. It is started before the tree is handed over, so a
  thread that cannot start fails the launch while the tree is still here to
  be killed. Only an exit it *saw* is told; after any other end of its wait
  (`ECHILD`, because a kill reaped the server first) it logs and stops,
  because claiming an exit that didn't happen would put the owner back into
  the very wait this card removes.

`TreeHandle` is now Windows-only. There a tree is a job that
`TerminateJobObject` ends from any thread, and `setpgid` has no Windows
counterpart, so the bug is Unix's; there is also no non-reaping wait to
build the Unix shape on without re-adding the `windows-sys` dependency T2152
dropped. The Windows path is unchanged: the owning thread waits, `kill()`
terminates the job.

Cost: one more thread per locally launched server on Unix, for the server's
lifetime. fe-lsp runs a handful of servers.

## Reuse

- `kiln_core::platform::ProcessTree`, unchanged, including the direct-child
  fallback in `kill` that this card's whole point is to reach.
- `rustix::process::waitid`. rustix is already a `cfg(unix)` dependency of
  fe-lsp (`crates/fe-lsp/Cargo.toml`, "Execute permission"), so no manifest
  change; `Cargo.toml` is outside this card's scope and stays untouched.
- `exit_of` factors out the `ExitStatus` -> `ExitInfo` conversion the two
  platforms' waits now share, rather than repeating it per branch.
- The regression test's fake server follows the repo's own
  re-run-this-binary-as-a-helper pattern
  (`crates/fe-workbench/src/tests/git_askpass.rs:42`,
  `crates/fe-git/tests/commit.rs:62`): a `#[test]` that acts as the helper
  when its environment variable is set.

## The tests

`crates/fe-lsp/src/tests/launcher/regroup_kill.rs`:

- `a_server_that_leaves_its_group_is_killed_and_dropped` (the card's named
  regression test). A tree's program leads a group of its own, and a group
  leader may not `setsid` (EPERM), so the fake server leaves its group the
  only other way open to it: it joins its launcher's group, which is in its
  session. The test asserts the fixture really is the bug's shape -
  `getpgid(server) != server` - before it kills anything, so it cannot pass
  vacuously. The server waits by reading its stdin to the end and the test
  holds that stdin open throughout, so a kill is the only thing that can end
  it; nothing with a spurious wakeup (a `park_timeout`) stands in for that,
  which would have let the test pass at base. The fixture does bound itself
  to 60 s, because at base the test's *own* drop of the server hangs until
  the server goes.
- `a_server_that_exits_by_itself_is_still_told_its_exit`. The owning thread
  now learns of a natural exit second-hand, from the watcher, so the exit of
  a server nobody killed is a behaviour this card put at risk and has to
  hold onto: `/bin/sh -c 'exit 7'` is reported as `code: Some(7),
  signal: None`.

At base (`84a7c242`) the regression test fails with `no exit after the kill
in 10s (waited 10.000283186s)`, and then its own drop hangs for the
fixture's whole 60 s. With the fix it passes in 0.035 s.

## Mutation check

Each mutation had to be applied (anchor counted), had to compile, had to
select tests, and had to name a test that failed; no FAIL line is read as
survival on its own.

| | mutation | killed by |
| --- | --- | --- |
| M1 | a kill waits for a natural exit first (the old behaviour) | `a_server_that_leaves_its_group_is_killed_and_dropped` |
| M2 | `kill()` asks for a wait instead of a kill | `a_server_that_leaves_its_group_is_killed_and_dropped` |
| M3 | the watcher never tells the owner that the server exited | `a_server_that_exits_by_itself_is_still_told_its_exit` |
| M4 | the exit code is dropped on the way out | `a_server_that_exits_by_itself_is_still_told_its_exit` |

Two mutations tried first were **equivalent**, not survivors, and are worth
recording so they aren't mistaken for a test gap: sending `Kill` instead of
`Exited` on a natural exit, and taking the `Exited` branch to
`ProcessTree::kill` instead of `ProcessTree::wait`. Both only ever run after
the watcher has *seen* the exit, and `ProcessTree::kill` on an exited but
unreaped child returns that child's true status (`process_tree.rs:237`), so
no test can tell them apart. M3 and M4 above replaced them.
