---
task_uid: "01m8cvnpmwna9cf1w56x2bayhq"
task: "T2151"
rev: 2
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "`cargo nextest run -p fe-workbench agent_command` passes unchanged, and `tests::agent_command_tree` passes: `cancelling_an_agent_command_ends_its_grandchildren` (a script that backgrounds `sleep` and traps TERM; Unix here, GH CI windows Test for the MSYS case), `a_command_that_exits_on_its_own_is_reaped_and_its_children_killed` (crates/fe-workbench/src/tests/agent_command_tree.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/process_group.rs is deleted: `rg -n 'crate::process_group|process_group::|mod process_group|process_group\\.rs' crates/fe-workbench` finds nothing (std's process_group(0)/kill_process_group and other crates' test names are out of scope)"
    required: true
    manual: false
  - id: "C3"
    text: "No Windows tree-kill copy remains in fe-workbench: `rg -n 'kill_tree|TerminateProcess' crates/fe-workbench` finds nothing (memory_report.rs keeps its ToolHelp snapshot for the memory report, and Cargo.toml keeps the windows-sys ToolHelp feature)"
    required: true
    manual: false
---

# Delete fe-workbench's process_group.rs: agent_command and pre_commit_checks onto kiln_core ProcessTree (reuse audit 1)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 1 (fold the second Windows path); the user approved acting on it. Every file:line below was re-checked on `main`.

# Delete fe-workbench's process_group.rs

After T2029 (run_process on `kiln_core::platform::ProcessTree`), T2059 (runs, tests, test lenses, notebook kernels, plugin dev builds through ProcessHost, whose local impl is on ProcessTree) and T2060 (formatter, vim filter, git CLI sites through ProcessHost), `crates/fe-workbench/src/process_group.rs` has two users left, and its Windows `win::kill_tree` (a Toolhelp32 parent-pid walk that misses MSYS/Cygwin descendants) is the third Windows kill implementation. This card removes it: this is the "fold the existing Windows paths" half that T2029 deliberately did not take.

- `agent_command.rs` (AI is local only, D § 10, so T2060 left it): `process_group::lead_group` :658, `group_of` :672, `kill` :683/:715, `exited` :693, `terminate` :707, `signal_of` :727, `GroupId` fields :547/:584/:623, `group_alive` :746, its own `GRACE` 2 s :79, `POLL` 5 ms :83 and `GRACE_POLL` 20 ms :90. Spawn through `ProcessTree::spawn`, signal through T2029's `TreeHandle`, wait with `try_wait`/`cancel_within(grace)`.
- `pre_commit_checks.rs:654` calls `process_group::no_window` (`ProcessTree` and `kiln_core::platform::without_console_window` already do that).
- `notebook_kernel_tests.rs:511` calls `crate::process_group::signal_of`: use `ExitStatusExt::signal` directly (Unix) or whatever T2059 left there.
- Delete `process_group.rs` and its `mod process_group;` (`lib.rs:116`).
- Test: `crates/fe-workbench/src/tests/agent_command_tree.rs`.
`lib.rs` is in many ready cards' scopes: the edit is one line, so the conflict is a trivial merge, but sequence it after the others if the lead prefers.
Later cards, not drafted: fe-dap (`launcher.rs:350,849`, `registry.rs:178,234`), fe-acp (`launch.rs:155,450`, `preflight.rs:354,386`), fe-git (`askpass.rs:320,571`, `cli.rs:98`), `fastedit/src/ipc.rs:863`, `fe-remote-client/src/ssh.rs:106`, `tenmoku-server/src/stdio.rs:57`.

## Reuse
Uses `ProcessTree` and `TreeHandle`; deletes a copy. Check `rg -n process_group crates` on the then-current main first: T2059/T2060 may already have removed some of the lines above.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

Reused: `kiln_core::platform::ProcessTree` (`spawn`, `try_wait`, `wait`,
`cancel_within`, `GRACE`) for `agent_command`, `without_console_window` for
`pre_commit_checks`, and the tests' `posix_sh`.

- `ProcessTree::cancel_within` blocks, so `agent_command` runs it on a scoped
  thread while the runner goes on reading the output through the grace. No
  `TreeHandle` is needed: the runner owns the tree.
- On macOS a cancelled command now ends once nothing in its group runs
  (`cancel_within` lists the members); before, the leader's zombie held the
  grace to its end. On Windows the tree is now a job object, terminated at once.
- `signal_of` moved to `agent_command`, which `notebook.rs` calls.

Copies left, outside this scope:

- `signal_of`: crates/fe-workbench/src/vim_filter.rs:500, the same as
  crates/fe-workbench/src/agent_command.rs's.
- "Is this process gone" test helpers: `tests::script_process_gone`
  (crates/fe-workbench/src/tests/mod.rs, added here) replaces `gone` at
  crates/fe-workbench/src/tests/run_process.rs:325,337. Similar ones by numeric
  pid: crates/fe-workbench/src/agent_command_tests.rs:357,
  crates/fe-workbench/src/vim_filter_tests.rs:773,
  crates/fe-workbench/src/notebook_tests/trust_revocation.rs:27.
