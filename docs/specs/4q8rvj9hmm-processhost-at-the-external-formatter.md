---
task_uid: "01m7x6f56y427gnb4q8rvj9hmm"
task: "T2060"
rev: 3
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "external_format.rs, vim_filter.rs, git_remote.rs, git_blame.rs and git_stage.rs spawn through the window's ProcessHost (crates/fe-workbench/src/tests/process_host_tools.rs records each through a wrapper)"
    required: true
    manual: false
  - id: "C2"
    text: "The existing formatter, vim filter and git tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "No process-group copy remains in the migrated sites: `rg -n 'process_group::' crates/fe-workbench/src/external_format.rs crates/fe-workbench/src/vim_filter.rs crates/fe-workbench/src/git_remote.rs crates/fe-workbench/src/git_blame.rs crates/fe-workbench/src/git_stage.rs` finds nothing, and neither `external_format.rs` nor `vim_filter.rs` has its own grace/poll wait loop (`rg -n 'const (GRACE|POLL|GRACE_POLL)' crates/fe-workbench/src/external_format.rs crates/fe-workbench/src/vim_filter.rs` finds nothing)"
    required: true
    manual: false
---

# ProcessHost at the external formatter, vim filter and git CLI sites (remote, blame, stage), no behaviour change (remote 1c, part 2)

# ProcessHost, part 2 (remote 1c)

D § 5 (ProcessHost row's site list), § 11 (format on save timeout unchanged), § 13 phase 1c. `agent_command.rs` also spawns, but AI is local only (D § 10): leave it.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Reuse (added 2026-11-26, reuse audit § 1)
- These sites run on the ProcessHost whose local impl is on `kiln_core::platform::ProcessTree` (card 1c-1, T2059; see its Reuse section). This card adds no process-group or tree-kill helper, and no grace/poll loop of its own.
- A site that has its own copy drops it: `external_format.rs` (`process_group::lead_group` :495, `exited` :602, `group_of`/`terminate`/`kill` :627-636, its own `GRACE` 1 s :94 and `POLL` 5 ms :97 loop) and `vim_filter.rs` (`GroupId` :319, `terminate`/`kill` :353-362, `group_of` :395, `lead_group` :456, `exited` :537, `signal_of` :509, :563-566) use `cancel_within(grace)`/`try_wait`/`kill` through the ProcessHost; the git sites' `process_group::no_window` (`git_blame.rs:1183`, `git_remote.rs:652,703`, `git_stage.rs:1010`) goes away because ProcessTree already sets `CREATE_NO_WINDOW`. The formatter's timeout (D § 11) is unchanged.
- `agent_command.rs` stays out (AI is local only) and keeps `process_group.rs` alive until card T2151 moves it.

## Implementation notes

Choices are in `docs/decisions/4q8rvj9hmm-process-host-tools.md`.

- Reused: part 1's `fe_host::ProcessHost`/`ProcessIo`/`ProcessExit::{wait, cancel_within}`/`ProcessKill`, `ProcSpec::on_login_path`, `run_process::GRACE` (re-exported as `vim_filter::GRACE` for its tests), `run_process::SystemLoginShell`, and in the tests `tests::process_host::Spawns` and `tests::open_with_hosts`.
- Shared, not copied: the formatter's and filter's run loops were copies; both now call `external_format::run_capped` (with `external_format::Stop`, no poll). The three git sites share `git_remote::git_cli`.
- The window's formatter runner (`workbench.rs`, added to the scope in r3) is `HostRunner::new` over a clone of the window's `hosts.process`, taken before `hosts` moves into the struct; `tests::process_host_tools::the_windows_format_runner_runs_on_its_host` checks it. `ProcessRunner` stays a unit struct (this machine's host) because `external_format_tests::real_runner_runs_a_process` (C2: unchanged) builds it.
- Follow-ups outside the scope: `git.rs:737` (`git_remote::repository`) and `git_branch_menu.rs:111,669` (`git_remote::git_read`) still run git on a `LocalProcess`, not the window's host (the lead files this follow-up); `vim_filter::signal_of` repeats `process_group::signal_of` until T2151 moves it.
- Test helpers (review F2): `tests::git` (isolated git, output trimmed) and `tests::run_command` (a workbench command as the palette runs it) are now shared in `tests/mod.rs`, and `tests/process_host_tools.rs` uses them. The copies outside the scope should switch to them in a follow-up: `git`: `git_remote_tests.rs:27`, `commit_diff_tests.rs:15`, `git_stage_hunk_tests.rs:19`, `tests/git_branch_menu.rs:37` (`git_at`, dated); `run_command`: `tests/process_host.rs:208`, `git_stage_hunk_tests.rs:130`, `harpoon_tests.rs:333`, `git_conflicts_tests.rs:45`, `line_ending_picker_tests.rs:72`, and the `fn run(id, cx)` in `buffer_picker_tests.rs:60`, `quickfix_panel_tests.rs:67`, `settings_editor_tests.rs:53`, `pane_resize_tests.rs:43`, `save_commands_tests.rs:77`, `harpoon_tests.rs:55`, `todo_commands_tests.rs:66`, `terminal_find_tests.rs:70`, `plugin_panel_tests.rs:1428`, `editorconfig_tests.rs:117`, `close_others_tests.rs:57`, `buffer_lines_picker_tests.rs:56`, `vim_buffers_tests.rs:39`, `todo_picker_tests.rs:285`, `close_many_tests.rs:54`, `close_tests.rs:37` (some may differ in context frame or drawing; check each).
- Deadline after the output closes (review F1): `run_capped` waits for the program on a thread of its own once both streams have ended, so a stop or the deadline is still heard and kills the tree; `tests::process_host_tools::a_run_past_its_deadline_after_its_output_closed_times_out` covers it.
- Behaviour notes: the grace before `SIGKILL` for a stopped formatter or filter is 2 s (the shared `run_process::GRACE`), not 1 s, since C3 removes the 1 s consts. The lead accepted this in r3; a stop or the deadline after both output streams have closed kills the tree at once.
