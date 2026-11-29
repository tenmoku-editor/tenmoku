---
task_uid: "01m8cvnqcmkg4kc3zgn4wn58hp"
task: "T2152"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "`tests::launcher::process_tree` passes: `a_server_started_through_the_launcher_leads_its_own_group`, `killing_the_server_ends_a_grandchild_it_started` (Unix; a fake server that backgrounds `sleep`), `dropping_the_server_ends_its_children`, and on Windows `a_child_started_before_the_job_is_assigned_still_dies` (crates/fe-lsp/src/tests/launcher/process_tree.rs; the Windows case runs in GH CI)"
    required: true
    manual: false
  - id: "C2"
    text: "The existing fe-lsp launcher tests pass unchanged: `cargo nextest run -p fe-lsp`"
    required: true
    manual: false
  - id: "C3"
    text: "No second implementation remains: `rg -n 'JobObject|process_group\\(0\\)|kill_process_group' crates/fe-lsp` finds nothing"
    required: true
    manual: false
---

# fe-lsp's launcher onto kiln_core ProcessTree: the language server and its children are in the job before they can start anything (reuse audit 1)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 1 (fe-lsp's own job object); the user approved acting on it. Every file:line below was re-checked on `main`.

# fe-lsp's launcher onto ProcessTree

`crates/fe-lsp/src/launcher.rs` is the second Windows implementation: `command.process_group(0)` :525 and :879, a `job::Job` (:1060) assigned *after* spawn (:545 `Job::for_process(child.id())`), and `kill_process_group` :973/:1037. The plugins-stage-3 decision doc (`docs/decisions/dqsjfernkt-plugins-stage-3.md:123`) says "anything the server starts before then escapes" and defers "moving fe-lsp onto ProcessTree" (:1335): this is that follow-up. `ProcessTree` creates the process suspended, assigns it to a KILL_ON_JOB_CLOSE job, and only then resumes it, so nothing escapes.

## Files
- `crates/fe-lsp/src/launcher.rs`: the language server spawn (:525 region) and the second spawn at :879 go through `ProcessTree::spawn`; stdio pipes come from `take_stdin`/`take_stdout`/`take_stderr`; the `Drop`/kill paths (:973, :1037, :1046) use `ProcessTree::kill`/`cancel`; delete the `job` module (:1057 on), the `process_group(0)` calls and the `rustix::process::kill_process_group` calls. Keep the existing "runs outside a job" warning's replacement honest: `ProcessTree::spawn` fails the spawn if it cannot assign the job, which is the right behaviour; say in the notes how `launcher.rs` handled that failure before.
- `crates/fe-lsp/Cargo.toml`: `kiln-core.workspace = true`; drop `windows-sys` job features and `rustix` if nothing else uses them.
- Tests: `crates/fe-lsp/src/tests/launcher/process_tree.rs`, declared in `tests/launcher.rs`.
T1739/T1741/T1742 touch `lsp.rs`, not this file (checked); T1991's wide glob does. Risk: kill ordering and zombie/pgid-reuse behaviour are subtle and Windows is hard to test here: lean on `kiln-core/tests/process_tree.rs`' semantics and add a Windows-gated case to the new test file that GH CI runs.

## Reuse
Uses `ProcessTree`; deletes the second Windows job-object copy. T2029 must land first (it adds `TreeHandle`, the cross-thread signal).

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

Reused: kiln-core's `ProcessTree` and `TreeHandle`
(`kiln/crates/kiln-core/src/platform/process_tree.rs`), unchanged. The
waiting-thread shape (one thread owns the tree and waits, others signal it
through a `TreeHandle`) follows fe-workbench's `run_process.rs`. The new tests
follow `kiln-core/tests/process_tree.rs`' approach: a grandchild holds the
server's stdout, so the output's end proves it has gone, with no sleeps.

- **Server launch** (`launch_local`): `ProcessTree::spawn` replaces
  `process_group(0)` + `async_process::Command` + `job::Job::for_process`.
  The pipes come from `take_stdin`/`take_stdout`/`take_stderr`, wrapped as
  async-process wrapped them itself: `async_io::Async` on Unix, `blocking::Unblock`
  on Windows (where a pipe can't join async-io's reactor). `blocking` is a new
  workspace line (already in the lock through async-process). fe-lsp no longer
  uses async-process or windows-sys; both are dropped from its Cargo.toml.
- **LocalProcess**: a thread named `fe-lsp server wait` owns the tree and
  calls `ProcessTree::wait`, which kills what the server left and reaps it,
  then sends the exit over a oneshot. `exited()` awaits that; `kill()` is
  `TreeHandle::kill` (SIGKILL to the group / `TerminateJobObject`), which
  signals nothing once the server is reaped, so the old "signal the pgid
  even after reaping" path, with its pid-reuse risk, is gone. `Drop` kills and
  waits for the reap, as before. If the thread can't start, the launch fails
  and the dropped tree is killed.
- **Login shell** (`capture_login_path`): `ProcessTree::spawn` + `try_wait`;
  `kill_group` is deleted, since returning drops the tree, which kills the
  group and reaps the shell.
- **The `job` module** is deleted.

Job-assignment failure, before and after: `launcher.rs` used to log
"language server … runs outside a job, so its children may outlive it" and
run the server anyway, without a job. Now `ProcessTree::spawn` fails the
spawn instead (the job is created first; a failed assignment kills the
suspended process), so the launch fails with that error and the server is
`Stopped` with it.

Behaviour that is now the same on both platforms rather than unchanged:

- On Unix, what a server left running when it exits by itself (a clean
  shutdown) is killed as it is reaped. Before, only `kill()` signalled the
  group, and a clean exit left it running; on Windows the job closed when
  `LocalProcess` dropped, so this matches what Windows already did.
- A login shell's profile that backgrounds something in the shell's group has
  it killed once the `PATH` is read; before, only a timed-out shell's group
  was killed. A daemon that detaches (`setsid`, as ssh-agent and gpg-agent do)
  leaves the group and is untouched.

Checks: `cargo nextest run -p fe-lsp` (399 pass on macOS);
`cargo clippy -p fe-lsp --tests -- -D warnings` on macOS and with
`--target x86_64-pc-windows-msvc` (C grammars stubbed with a no-op compiler
for the check only). The Windows test runs in GH CI.

Copies found but out of scope:

- fe-dap's adapter launcher is a third copy of the same pattern:
  `process_group(0)` at `crates/fe-dap/src/launcher.rs:350`, `async_process`
  spawn at :361, and `kill_process_group` at :849 (`LocalProcess`, :798). It
  has no job on Windows at all, so an adapter's children outlive a kill there.
  It should move onto `ProcessTree` the same way.
- Stale docs out of scope: `crates/fe-lsp/src/lib.rs:76-80` still says
  async-process starts a thread and reaps through `SIGCHLD` for fe-lsp, and
  the root `Cargo.toml:115-116` comment says fe-lsp's processes go through
  async-process and `killpg` through rustix.
