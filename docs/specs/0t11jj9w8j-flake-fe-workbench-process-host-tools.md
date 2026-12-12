---
task_uid: "01m9j9qckwz4teqr0t11jj9w8j"
task: "T2485"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "No test in tests::process_host_tools starts a rust-analyzer (or any language server) that is still alive after the test ends; 20 runs under load leave none orphaned"
    required: true
    manual: false
  - id: "C2"
    text: "The tests still assert the same ProcessHost spawns (git blame, ls-files, rev-parse, formatter, filter)"
    required: true
    manual: false
---

# Flake: fe-workbench process_host_tools tests (a_line_commit_runs_git_blame_on_the_windows_host) leak a real rust-analyzer that outlives the test and holds the pipeline slot

## Problem

`fe-workbench` test `tests::process_host_tools::a_line_commit_runs_git_blame_on_the_windows_host` leaks a real `rust-analyzer`. The `window()` helper in `crates/fe-workbench/src/tests/process_host_tools.rs` opens a trusted window on a temp repository with `a.rs`, so the Rust language server starts. When the test ends, nothing stops it: it is reparented to launchd and keeps running with the test's `REGATTA_PIPELINE_UNIT` mark.

Regatta frees a pipeline slot only once none of the run's processes are alive. So one leaked server holds the Mac's only slot (`max_parallel = 1`) after its run ends, and every queued gate, finish and post-merge check waits behind it. On 12-11 pid 48006, from post-merge run 01m9j6xwtg (temp dir `.tmpQEXUje`), held slot 0 after the run passed at 10:12Z. Five runs queued behind it. This is the fourth test-leaked rust-analyzer since 12-06 (see T2382 for the notebook-kernel equivalent).

The other tests in that file use the same helper (`a_stage_runs_git_on_the_windows_host`, `a_fetch_runs_git_on_the_windows_host`, the formatter and filter tests), so they may leak too.

## Fix

These tests check which git/formatter commands go through the window's `ProcessHost`. They don't need a language server. Make the file's `window()` helper open its window with language servers off, or with no server available, using an existing test switch or settings in `src/tests/mod.rs` if there is one. Check `rg` in `crates/fe-workbench/src/tests/` for how the LSP tests and other git tests avoid starting real servers, and reuse that rather than adding a new mechanism. If no such switch exists, stop any servers the window started when the test ends.

Test-only change: this is a chore, not a bugfix.

## Proof

Run the file's tests 20 times under load (for example `cargo nextest run -p fe-workbench process_host_tools` in a loop while a workspace build runs). After each run, `ps -axo pid,ppid,command | rg rust-analyzer` shows no rust-analyzer with ppid 1 and a cwd under the tests' temp dirs (`lsof -a -p <pid> -d cwd`). Record the commands and result in Implementation notes.

## Scope note (lead, 12-12)

The fix belongs in this file's own `window` helper (for example open `a.txt` instead of `a.rs`, so no language server starts, or turn language servers off for the window there). `src/tests/mod.rs` is out of scope so this card can run beside T2319, which holds that file. If the fix truly needs a change there, block and say why.

## Implementation notes

- Reused `tests::no_servers` (`crates/fe-workbench/src/tests/mod.rs`), the
  switch `open_trusted` uses: the file's `window()` calls it before the window
  opens. `mod.rs` is unchanged, and so are the tests' assertions.
- Before the fix, one `cargo nextest run -p fe-workbench process_host_tools`
  left a `rust-analyzer` with ppid 1 and a temp-dir cwd, from
  `a_fetch_runs_git_on_the_windows_host`.
- After the fix, 20 runs of the same command: 6/6 passed each time, and no run
  left a new `rust-analyzer` or a new process with this file's
  `NEXTEST_TEST_NAME` (`pgrep -f rust-analyzer` and `ps axeww`, compared with
  the list from before the loop). The load was synthetic rather than a
  workspace build: two busy loops per core, load average 24–55.
- Orphans from earlier runs are still alive on the Mac (not stopped here):
  62440, 64329, 68171, 68713, 87755 and 91950 are from this file's tests.
  63116 is from another test,
  `a_rootless_restored_session_never_says_not_a_repository`, which may need a
  card of its own.
