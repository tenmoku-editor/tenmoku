---
task_uid: "01m8k7hwwygajqpa52w9hwr7vm"
task: "T428"
rev: 2
type: "refactor"
complexity: "l"
criteria:
  - id: "C1"
    text: "`ProcessHost::spawn(ProcSpec{program, args, env, cwd, stdio}) -\u003e ProcessIo{stdin, stdout, stderr, exited, kill, pid}`, `which(program)` and `login_path()` in fe-host, with today's spawning (process groups, tree kill) as LocalProcess"
    required: true
    manual: false
  - id: "C2"
    text: "RunProcess (incl. run_to_end), the test runner, test lenses, notebook kernels and plugin dev builds spawn through the window's HostSet (crates/fe-workbench/src/tests/process_host.rs records every spawn through a wrapper)"
    required: true
    manual: false
  - id: "C3"
    text: "Trust refusals (`Refused::Untrusted`) and cancellation behave as before; the existing run, test and notebook tests pass"
    required: true
    manual: false
  - id: "C4"
    text: "No process-group copy remains in the migrated sites: `rg -n 'process_group::' crates/fe-workbench/src/run_process.rs crates/fe-workbench/src/test_lens.rs crates/fe-workbench/src/notebook_kernel.rs crates/fe-workbench/src/plugin_dev.rs crates/fe-workbench/src/test_runner.rs crates/fe-workbench/src/build_runner.rs` finds nothing"
    required: true
    manual: false
  - id: "C5"
    text: "fe-host's local impl is on ProcessTree and adds no helper of its own: `rg -n 'ProcessTree' crates/fe-host/src` finds the spawn, and `rg -n 'process_group\\(|kill_process_group|CreateJobObject|Toolhelp|libc::kill' crates/fe-host/src` finds nothing"
    required: true
    manual: false
---

# ProcessHost with a local impl, used by runs, tests, test lenses, notebook kernels and plugin dev builds, no behaviour change (remote 1c) (Mac T2059)

# ProcessHost, part 1 (remote 1c)

D § 5 (ProcessHost row), § 9 (what trust gates is unchanged), § 13 phase 1c.
Read `crates/fe-workbench/src/{run_process,process_group}.rs` first. T1727 (blocked) edits plugin_dev.rs; T2029 is about Windows process groups. The formatter, vim filter and git CLI sites are card 1c-2.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Reuse (added 2026-11-26, reuse audit § 1)
- The local impl spawns and kills through `kiln_core::platform::ProcessTree` (`kiln/crates/kiln-core/src/platform/process_tree.rs`: `spawn`, `spawn_in` for a cwd resolved under the root, `take_stdin/stdout/stderr`, `try_wait`, `cancel_within(grace)`, `kill`, `id`) and T2029's `TreeHandle` for signalling from another thread. `ProcessIo.kill`/`exited`/`pid` map onto those. `crates/fe-host/Cargo.toml` gains `kiln-core.workspace = true` (fe-host must not depend on GPUI or the fe-* crates; kiln-core is neither).
- Neither card adds another process-group or tree-kill helper: no `process_group(0)`, `kill_process_group`, `CreateJobObject`, Toolhelp32 walk or `libc::kill(-pgid` in fe-host. The Windows behaviour is ProcessTree's (created suspended, in a job), which is what fixes T2029's MSYS grandchildren for every site below.
- Each site this card migrates drops its own copy: `run_process.rs` (:314-343, :614-629, :702: T2029 lands first and has already moved it onto ProcessTree, so build on that), `notebook_kernel.rs` (:581, :604, :630, :795, :874-898 and its own grace/poll), `test_lens.rs`, `test_runner.rs`, `build_runner.rs`, `plugin_dev.rs`. After this card `process_group.rs` is only used by `agent_command.rs`, the formatter, vim filter and git sites (card 1c-2) and its remaining `no_window` callers; card T2151 deletes it. Delete from `process_group.rs` whatever this card leaves unused.
- This card needs T2029 first (it changes the same lines of `run_process.rs` and `process_group.rs`).

## Implementation notes

Choices and limits: `docs/decisions/52w9hwr7vm-process-host.md`.

- **Reused.** `kiln_core::platform::ProcessTree` (`spawn`, `take_*`,
  `try_wait`, `wait`, `kill`, `cancel_within`, `id`) and `TreeHandle` are
  `LocalProcess`'s whole implementation. `TreeHandle` is **extended** with
  `interrupt()` for the kernel's SIGINT, so fe-host signals nothing itself.
  fe-lsp's `LoginPath` backs `which`/`login_path`
  (`run_process::SystemLoginShell`).
- **Dropped copies.** `run_process.rs`'s merged pipe and its direct
  `ProcessTree` use; `notebook_kernel.rs`'s `lead_group`, `group_of`,
  `stop_now`, `interrupt_group` (`libc::kill`) and its own
  terminate/poll/kill grace (`cancel_within` now); `test_lens.rs`'s
  `Command::new("cargo")`; `test_runner.rs`'s `LoginPath` call.
  `process_group.rs` has nothing left unused: the formatter, vim filter and
  agent command still use all of it.
- **Test helpers.** `tests::open_with_hosts` (tests/mod.rs) is `open` with
  given hosts, and `open` now calls it. `tests::Disk` (tests/mod.rs) is a
  shared `ProjectFiles` on the disk, which tests set through `TestFiles`.
  15 private copies of it remain, outside this card's scope. They could use
  it in a follow-up: `test_lens_tests.rs:31`,
  `tests/debug_gutter/frames_after_save.rs:35`, `tests/debug_commands.rs:40`,
  `tests/gradle_custom_task.rs:21`, `tests/debug_test.rs:43`,
  `quickfix_fill_tests.rs:29`, `tests/build_timeline_view.rs:108`,
  `tests/test_run_view.rs:44`, `tests/debug_session.rs:50`,
  `tests/test_runner.rs:65`, `test_commands_tests.rs:596`,
  `tests/editor_menu_context.rs:359`, `tests/debug_gutter.rs:41`,
  `tests/debug_java.rs:60`, `tests/run_widget_b3.rs:19`.
  `tests/host_set.rs`'s own `open` could use `open_with_hosts` too.
- **Scope.** Respecced to add the `HostSet` construction sites (fe-project
  `fs_ops/host.rs`, fe-remote-client `remote/mod.rs`, `tests/host_set.rs`,
  `workbench.rs`), `RunProcess::start`'s and `Kernel::start`'s other callers
  (`pre_commit_checks.rs`, `tests/run_process.rs`,
  `notebook_kernel_tests.rs`), kiln-core's `process_tree.rs` (`interrupt`),
  `Cargo.lock`, and `tests/test_lens_targets.rs` for the carried T383
  findings.
- **plugin_dev.** Its only spawn is Windows' `mklink /J` into the local
  extensions directory. It stays local; see the decision doc.
