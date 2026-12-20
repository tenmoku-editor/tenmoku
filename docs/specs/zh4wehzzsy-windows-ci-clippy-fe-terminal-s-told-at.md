---
task_uid: "01ma955m4w34ccnqzh4wehzzsy"
task: "T2626"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo clippy -p fe-terminal --all-targets --target x86_64-pc-windows-msvc -- -D warnings passes on the Mac with the stub tools in the spec (quote the Finished line)"
    required: true
    manual: false
  - id: "C2"
    text: "cargo clippy -p fe-terminal --all-targets -- -D warnings and fe-terminal's tests pass on macOS unchanged"
    required: true
    manual: false
---

# Windows CI Clippy: fe-terminal's told_at_once (session.rs:593) and keeping_history (shell.rs:1162) are dead code off unix since T2338, failing clippy -D warnings on every main run since 12-13

## Problem

GitHub CI `windows` on main runs `cargo clippy --workspace --all-targets -- -D warnings` and has stopped in
fe-terminal since 39037da51 (T2338, 12-13; first run 49163747996 at 1ca94509d) with two dead-code errors:

- `told_at_once` (crates/fe-terminal/src/session.rs:593) is only read in the `#[cfg(unix)] impl Link`.
- `keeping_history` (crates/fe-terminal/src/shell.rs:1162) is only called from a unix-only path
  (crates/fe-terminal/src/pty_loop.rs:368).

Those errors hide whatever Windows errors come after them (fe-workbench's remote_connect ones are T2624).

## Fix

Gate each item to where it's used, `#[cfg(unix)]` on the field (and its initialisers) and on the method,
or `#[cfg_attr(not(unix), allow(dead_code))]` where gating would spread cfgs through shared code. No
behaviour change on any platform. Only fe-terminal is in scope: list any further Windows errors in other
crates in Implementation notes, with file:line, for the lead to file.

## How to check (no Windows lane)

Cross-target clippy on the Mac (the x86_64-pc-windows-msvc target is installed). Grammar build
scripts and gpui need three stub tools, as scripts outside the repo (e.g. under $TMPDIR):

- `CC_x86_64_pc_windows_msvc` and `CXX_x86_64_pc_windows_msvc`: a shell script that creates an
  empty file at the path after `-o` (or in a `-Fo<path>` argument) and exits 0.
- `AR_x86_64_pc_windows_msvc`: a script turning `-out:X objs…` into `/usr/bin/ar rcs X objs…`.
- `RC_x86_64_pc_windows_msvc`: a script named `llvm-rc` that, when any argument is `/?`, prints
  `OVERVIEW: LLVM Resource Converter`, and otherwise creates the file named by `/fo`.

With those exported, `cargo clippy -p fe-terminal --all-targets --target
x86_64-pc-windows-msvc -- -D warnings` must pass. Quote the passing lines into the criteria
evidence. The lead pushes the lane head to a `ci/` draft PR for real Windows CI evidence.

## Implementation notes

- `told_at_once` and `keeping_history` are each `#[cfg(unix)]`. The field is only
  initialised through `Link`'s `Default`, so no initialiser needed a gate. No new
  components.
- macOS: one `cargo test -p fe-terminal` run failed
  `the_view_returning_to_the_bottom_forgets_the_prompt` at
  `tests/shell_integration.rs:36` (`Terminal::spawn(..).expect("spawn")`); later
  runs passed. The unix build of the code is unchanged.

Windows errors left in other crates (workspace cross-clippy with `--keep-going`;
crates that depend on a failing one were not checked, so there may be more):

- `crates/fe-buffer/tests/undo_tree_store.rs:159,162,163,164,170,177,183`: dead code.
- `kiln/crates/kiln-platform/tests/crash_report.rs:497,499`: dead code.
- `crates/fe-git/src/lib.rs:579`: dead test helper `git`.
- `fe-workbench` lib: `src/debug_session.rs:1820` (unused `cx`);
  `src/project_panel.rs:658`; `src/remote_ports.rs:44,47,52,60,80,88,98,195,234,550,562`;
  `src/remote_window.rs:463,1393,1418,1450`; `src/workbench_root.rs:103` (dead code).
- `fe-workbench` lib test: `src/tests/remote_trust.rs:34` (E0432);
  `src/lane_buffers_tests.rs:763,872` (E0433, `os::unix`);
  `src/tests/compare_folders.rs:11,18`, `src/tests/debug_attach.rs:10,15,20`,
  `src/tests/github_auth.rs:10,15,21` (unused imports).
