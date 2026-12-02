---
task_uid: "01m8t8fz6fateht32xmb8gdza5"
task: "T2266"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "GH CI windows Test (draft PR from a ci/* branch; cite its run id) passes the 8 fe-workbench tests::remote_no_ai tests that fail at 7837c611f (run 46776318523): a_remote_windows_dock_has_no_agents_or_chat_panel, a_remote_windows_palette_hides_the_ai_commands, ai_changes_never_joins_a_remote_windows_rail, ask_about_selection_in_a_remote_window_shows_the_notice, new_chat_in_a_remote_window_shows_the_notice, show_agents_in_a_remote_window_shows_the_notice, show_ai_changes_in_a_remote_window_shows_the_notice, the_chat_key_in_a_remote_window_shows_the_notice"
    required: true
    manual: false
  - id: "C2"
    text: "Same run passes fe-workbench tests::remote_pty_window::a_remote_windows_shell_task_runs_on_the_host_in_its_folder and ::a_remote_windows_terminal_runs_the_hosts_login_shell_in_the_project_folder; a remote window's shell task runs /bin/sh -c on every client OS (task_options_for), and a local Windows task still runs PowerShell (task_run_tests.rs pin unchanged)"
    required: true
    manual: false
  - id: "C3"
    text: "Same run passes fe-workbench lsp_consent::project::what_runs::a_file_changed_before_the_first_launch_is_refused_and_asked_about and ::a_python_server_s_environment_interpreter_is_run_too, with production path building unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "The windows job's Test step on that run reports 0 failed, and the macOS and linux jobs pass; on the gate the fe-workbench tests pass with no Unix expectation edits"
    required: true
    manual: false
---

# fe-workbench on Windows: the 12 tests failing on every main CI run (remote_no_ai ssh location, remote pty stand-in shell and task line, what_runs path separators)

# fe-workbench on Windows: 12 tests that fail on every main CI run

GH CI 46776318523 on 7837c611f, windows job, Test step: 11765 run, 12 failed.
The same 12 fail on every main run back to at least 46507983213 (11-30); none
fail on macOS or Linux. Read the failures with
`gh run view 46776318523 --log-failed`.

Remote windows can't open on a Windows client in v1: fe-remote-client's
`RemoteHost` and `SshTransport` are `#[cfg(unix)]`, hosts are POSIX only, and
the Windows client is phase 12 (docs/decisions/j8wvgszah0-remote-development.md,
"Inside a window, paths stay PathBuf" and the phase table). So no user sees
these failures. Groups 1 and 3 are test-only. Group 2 has one production line
that can't be reached today (see below).

## 1. remote_no_ai.rs: 8 tests, `Err(Path)` at :72:70

`ssh()` builds `ssh://neon{root}` from a temp dir. On Windows that is
`ssh://neonC:\Users\...`. It has no `/` after the host, so
`ProjectLocation::parse` returns `LocationError::Path`.

Fix (test only): write the root as a POSIX path. On Unix it stays the same
string as today. On Windows, put `/` before the root and turn each `\` into
`/` (`/C:/Users/runneradmin/.../.tmpX`). `:` is URL-safe, so it parses. The
launch root and the hosts don't change. Don't use a fixed path: the window
expects the launch root to be the location's path.

## 2. remote_pty_window.rs: 2 tests

- `a_remote_windows_shell_task_runs_on_the_host_in_its_folder` (:188): got
  `powershell.exe -NoLogo -NoProfile -Command "make all"`, expected
  `/bin/sh -c "make all"`. `task_options_for` (terminal_panel.rs) uses
  `sh_c`, which picks the shell by *this* machine's OS (`#[cfg(windows)]`
  gives PowerShell). In a remote window the line runs on the host, and hosts
  are always POSIX. So for `remote`, `task_options_for` must use `/bin/sh -c`
  whatever the client OS. The expectation is right and production is wrong.
  No user can reach this until phase 12, so this card is a chore and not a
  bugfix. Fix: make the `/bin/sh -c` builder exist on every OS. Use it when
  `remote` is set, and keep `sh_c` for local tasks. Unix behaviour doesn't
  change, and local Windows tasks still use PowerShell (task_run_tests.rs:183
  pins that).
- `a_remote_windows_terminal_runs_the_hosts_login_shell_in_the_project_folder`
  (:149, `expect("a session")`): the test's stand-in `Host::open` falls back
  to running `/bin/sh` locally through `LocalPty`. Windows has no `/bin/sh`,
  so the open fails and no session view is left. Check this on the first CI
  run. Fix (test only): on Windows, the stand-in runs a shell this machine
  has for the host's login shell (`None`) and for `/bin/sh -c line`, for
  example `%ComSpec% /C line`, or `LocalPty`'s default shell for `None`. It
  still *records* exactly what it was asked for, so the assertions stay the
  same on every OS. After the production fix above, the shell-task test needs
  the same substitution.

## 3. what_runs.rs: 2 tests, separator mismatch

Production returns real native paths (`...\tools\ls`,
`...\env\Scripts\python.exe`), and that is correct. The tests build their
expectations with `root.join("tools/ls")` (:141) and
`root.join("env/Scripts/python.exe")` (:353, :356 and the later uses), which
on Windows gives a mixed `...\tools/ls`. Fix (test only): join the
components one at a time, or map `/` to `MAIN_SEPARATOR` in the expected
path. `write()` can keep taking `/` names.

## Scope and evidence

Change only the four files in scope. Don't touch `tests/mod.rs` (T2055 owns
it), because both test modules are already declared there. Prove the fix
with a draft PR from a `ci/*` branch, as T1967 did: cite its run id. On the
Mac gate, `cargo nextest run -p fe-workbench` for these modules passes with
no Unix expectation changes.

## Respec r2: T2060's Windows Clippy and Linux test failures

Run 46820265251 showed the Windows job fails at Clippy before Test, on code
from T2060 (8b7bf59b5): unused imports on Windows in
`crates/fe-workbench/src/tests/process_host_tools.rs` (lines 11-22) and an
unused `run` in `crates/fe-workbench/src/vim_filter.rs:426`. Both files are now
in scope. Gate the Windows-unused imports and function with `cfg` (or move them
into the cfg'd blocks that use them); no `allow(unused)` blanket. The Linux Test
step also failed on
`tests::process_host_tools::a_vim_filter_runs_on_the_windows_host`
(process_host_tools.rs:116): find out why and fix it in these two files, or
block with the cause if the fix lies elsewhere. Windows Clippy and Test, and
Linux Test for that test, must pass on the same draft PR run.
