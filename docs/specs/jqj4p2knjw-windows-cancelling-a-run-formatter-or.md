---
task_uid: "01m7vhpm9ac4vmw8jqj4p2knjw"
task: "T2029"
rev: 3
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "On Windows, `run_process.rs` spawns its program through `kiln_core::platform::ProcessTree` (created suspended, in a KILL_ON_JOB_CLOSE job before it can start a child) and cancel, quit and the stopper end every process in the job; `process_group.rs` gets no Windows job code and its public API and Unix behaviour are unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test (draft PR evidence) passes the three tests::run_process cancel tests (cancel_kills_the_whole_process_group, a_cancel_kills_on_time_while_the_main_thread_is_behind, a_cancel_kills_on_time_while_the_sink_is_blocked) with no LEAK; they fail on main's Windows run"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs of tests::run_process are unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "`cargo nextest run -p kiln-core --test process_tree_handle` passes: `a_handle_ends_the_tree_from_another_thread`, `a_handle_signalled_after_the_tree_is_reaped_is_a_no_op`, `terminate_then_kill_through_the_handle_ends_a_term_ignoring_child` (kiln/crates/kiln-core/tests/process_tree_handle.rs; Unix and Windows)"
    required: true
    manual: false
  - id: "C5"
    text: "No fourth Windows implementation: `rg -n 'CreateJobObject|AssignProcessToJobObject|SetInformationJobObject|Win32_System_JobObjects' crates/fe-workbench` finds nothing, and `rg -n 'process_group::|lead_group' crates/fe-workbench/src/run_process.rs` finds nothing"
    required: true
    manual: false
---

# Windows: cancelling a run, formatter or kernel leaves MSYS/Cygwin grandchildren running: process_group's parent-pid kill_tree misses them; make a Windows group a Job Object

# Windows run cancel leaves MSYS grandchildren running: kill_tree misses them

GH CI windows Test, on main (29c702520's run) and on every T1976 PR run (r1, r2, r4) and win-r3: three `fe-workbench tests::run_process` tests fail with nextest `FAIL + LEAK`:

- `cancel_kills_the_whole_process_group`: "the child sleep outlived the cancel" (run_process.rs:331), 20 s after the cancel.
- `a_cancel_kills_on_time_while_the_main_thread_is_behind`: "not killed after 7.0s" (:494).
- `a_cancel_kills_on_time_while_the_sink_is_blocked`: "not killed after 7.0s" (:564).

Each script is `trap '' TERM; sleep 30 & echo $!; wait` (or `; yes`) run by Git for Windows' `sh.exe` (`tests::posix_sh`, T429). The cancel runs `process_group::terminate`, which on Windows is `win::kill_tree(leader pid)`: one Toolhelp snapshot, a walk of `th32ParentProcessID` links from the leader, then `TerminateProcess` from the leaves up. The `sleep 30` survives, and the LEAK shows it still holds the run's stdout/stderr pipes after the test ends, so it is the production kill that misses it, not only the test's `gone()` probe (`kill -0` through the same MSYS sh).

Likely cause: a parent-pid walk can't follow MSYS/Cygwin descendants. bash forks (a new Windows process) and the fork execs `sleep` (another new Windows process); the Windows parent of the exec'd process can be a process that has already exited, so no chain links it to the leader, and anything started between the snapshot and the terminations escapes too. The same gap affects every `process_group` user on Windows (run_process, agent_command, external_format, notebook_kernel, vim_filter): a cancelled run, formatter or kernel can leave descendants running.

## Reuse (added 2026-11-26, reuse audit § 1)

`kiln_core::platform::ProcessTree` (`kiln/crates/kiln-core/src/platform/process_tree.rs`: `spawn` :55, `try_wait` :115, `kill` :136, `cancel_within` :171, `wait` :201) already is the Windows fix sketched below: the program is created suspended with `CREATE_NO_WINDOW`, assigned to a `KILL_ON_JOB_CLOSE` job, then resumed, and the tree is ended with `TerminateJobObject`; on Unix it leads its own process group, gets SIGTERM then SIGKILL, and is never reaped before the last signal. `fe-lsp/src/launcher.rs:1060` (a job assigned after spawn) is a second Windows implementation and `process_group.rs` `win::kill_tree` the third. **This card must not add a fourth**: no `CreateJobObject`, `AssignProcessToJobObject` or `Win32_System_JobObjects` in fe-workbench.

- The fix lands in ProcessTree once and `run_process.rs` (the three failing tests' path) spawns through it. What `ProcessTree` lacks for run_process is cross-thread signalling: the stopper thread (`stop_when_cancelled`, run_process.rs:~330) and the quit path (`Shared::quit`, :~310) signal with a copyable `GroupId` while the tree is owned by the runner thread. Add to `process_tree.rs` a `Clone + Send + Sync` `TreeHandle` from `ProcessTree::handle()` with `terminate()` (SIGTERM; Windows: `TerminateJobObject`) and `kill()` (SIGKILL; same). It is a no-op once the tree is reaped: a flag shared with the tree, set before the reap under the lock the signal takes, so a late signal can never reach a recycled pgid (the property run_process.rs's `State.group` comment relies on today). On Windows the handle shares the job, so it stays valid as long as it is held. Export it from `platform/mod.rs`.
- `run_process.rs`: replace `lead_group` (:614) + `command.spawn()` + `group_of` (:629) + `exited` (:702) with `ProcessTree::spawn(&mut command)`, `take_stdout`/`take_stderr`/`take_stdin`, `try_wait`/`wait`; `State.group` becomes `Option<TreeHandle>`; the 2 s `GRACE` between terminate and kill stays run_process's. Behaviour on Unix is unchanged (the existing Unix tests are the check).
- `process_group.rs`: no rewrite and no job code. Its other callers (`agent_command`, `external_format`, `notebook_kernel`, `vim_filter`, the `no_window` users) are untouched here, so they keep the old `kill_tree` until they move: T2059 moves the notebook kernel (and run_process behind ProcessHost) and T2060 the formatter and vim filter onto a ProcessHost whose local impl is on ProcessTree, and card T2151 moves `agent_command` and deletes the file. Add a module doc line saying so, including that `kill_tree` is known to miss MSYS descendants.
- `crates/fe-workbench/Cargo.toml`: `kiln-core.workspace = true`; no `windows-sys` job feature.

**Folding the three Windows kill paths is not in this card.** Doing all of it (fe-workbench's other callers, fe-lsp's launcher with its own job, dap/acp/git) would make this larger than m. They are separate cards: T2151 (delete `process_group.rs`, after T2059/T2060) and T2152 (fe-lsp launcher onto ProcessTree); fe-dap, fe-acp, fe-git, ipc, ssh and tenmoku-server follow later.

Fix, original sketch (superseded by the Reuse section above: do it in kiln-core's ProcessTree, not in process_group.rs; kept for the reasoning, and the Job Object ordering notes apply to ProcessTree's existing code):
- On Windows a group is a Job Object: the leader is put in a new job before it can start anything (e.g. spawn with `CREATE_SUSPENDED`, `AssignProcessToJobObject`, then resume its primary thread, found by a `TH32CS_SNAPTHREAD` snapshot, since std's `Child` gives no thread handle), and `terminate`/`kill` call `TerminateJobObject`. Descendants inherit the job whatever their parent pid. Consider `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so a dropped group can't leak, but only if every caller keeps the job until it has killed the group.
- Keep the public shape (`lead_group`, `group_of`, `terminate`, `kill`, `exited`) if possible; if `GroupId` must carry a handle, update the callers in scope. Add the `Win32_System_JobObjects` windows-sys feature in crates/fe-workbench/Cargo.toml.
- Keep `kill_tree` only as a fallback if a job can't be made or assigned (say so in the decision notes).
- Unix behaviour is unchanged.

The three tests are the regression tests. They fail at base only on Windows: on macOS and Linux they pass at base (the Unix process-group kill works), so the base run on a non-Windows host can't show the failure. GH CI's windows Test is the evidence. If the test probe turns out to be wrong too (e.g. `kill -0` sees an MSYS pid entry after the Windows process is gone), fix it in tests/run_process.rs as well and say so.

## Implementation notes

- **Reused:** `kiln_core::platform::ProcessTree` (spawn, `take_stdout`/`take_stderr`, `try_wait`, `wait`, `kill`). I extended it with `TreeHandle` (`ProcessTree::handle()`, exported from `platform/mod.rs`). The tree and its handles share one `Signals`, which holds the group or job and a `reaped` flag behind a mutex. `TreeHandle::terminate`/`kill` signal only under that lock and only while the flag is unset. `ProcessTree::kill`, the only path that reaps, sets the flag before `child.wait()`. A late signal from the stopper or quit therefore never reaches a recycled pgid. Both calls return whether they sent anything. On Windows the handle shares the job and keeps it open, so kill-on-close waits for the last handle. The tree runs `TerminateJobObject` before it reaps, so nothing of the tree outlives it meanwhile.
- **run_process.rs:** `lead_group`, `command.spawn()`, `group_of` and `exited` are replaced by `ProcessTree::spawn` and `try_wait`. `State.group: Option<GroupId>` is now `State.tree: Option<TreeHandle>`. The stopper, quit and the `killed` handshake are unchanged, and so is `GRACE`. When the exit status can't be read, `try_wait`'s `Err` counts as exited, so the run fails through `wait` instead of polling forever. The old `exited` returned false there.
- **One deliberate change, on every OS:** a program that exits by itself is reaped with `ProcessTree::wait`, which also kills what it left running in its tree. Before, on Unix, members left in the group after the leader exited and the output pipes closed kept running. This is ProcessTree's "nothing outlives it" contract, and on Windows the job's kill-on-close would do the same. The existing Unix tests still pass.
- **process_group.rs:** only a module doc paragraph was added: it is being replaced, `kill_tree` misses MSYS descendants, and T2059/T2060/T2151 do the moves. It has no job code, and its API and Unix behaviour are unchanged. `crates/fe-workbench/Cargo.toml` gains `kiln-core.workspace = true` and no windows-sys feature.
- **Tests:** `kiln/crates/kiln-core/tests/process_tree_handle.rs` has the three C4 tests (Unix and Windows). On macOS, tests::run_process passes 14/14. Cross-target `cargo clippy --target x86_64-pc-windows-msvc -p kiln-core --all-targets -D warnings` is clean. fe-workbench can't be cross-checked from macOS (wasmtime-internal-fiber needs `windows.h`). Its run_process.rs now has no `cfg(windows)` code of its own.
- **Review r1:** F2: the handle tests now check that the grandchild's output ends after the handle's kill and before `wait`, which would kill the tree by itself. F3: after the scope addition, `kiln/crates/kiln-core/tests/support/process_tree.rs` holds `EOF_WITHIN`, `script`, `command`, `line_with` and `ends`. `process_tree.rs` and `process_tree_handle.rs` both take it with `#[path] mod support`.
- **Windows CI (draft PR #15, ci/t2029-windows):** run 46221908285, windows job 141218272079, on 885ea4202. That is e1f6aa27c plus one CI-only commit kept off the lane: `#[cfg_attr(windows, allow(dead_code))]` on kiln-plugin's Unix-only `ran_in`. Windows clippy fails on main without it since T2089 (main 10dbb6915, job 141201472260), and the Test step is then skipped. In that run all three tests::run_process cancel tests and all three process_tree_handle tests PASS, with no LEAK anywhere in the log. At 29c702520 (run 44673847991, job 136080870665) the three cancel tests were FAIL + LEAK. The run's other failures are outside this change: 12 FAIL and 1 TIMEOUT on Windows (plugin path roots, lsp, update_check_channel, fe-remote-proto), and on Linux fastedit::plugins the_preview_setting_applies_live, a wasm call past its 100 ms deadline. None of them is in run_process or kiln-core.
