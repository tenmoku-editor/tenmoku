# ProcessHost, part 1 (T428, remote 1c)

Choices made cutting D § 5's `ProcessHost` row
(`docs/decisions/j8wvgszah0-remote-development.md`) for runs, test runs,
builds, test lenses and the notebook kernel.

## Shape

- `fe_host::ProcessHost`: `spawn(ProcSpec) -> io::Result<ProcessIo>`,
  `which(program)`, `login_path()`. `HostSet` gains `process`.
- `ProcSpec { program, args, env, cwd, stdio }`. `ProcStdio` has a `Pipe`
  (`Null`, `Piped`) for stdin and stdout, and an `ErrPipe` for stderr whose
  `Stdout` writes it into stdout's pipe. That is a run's `RunSpec::merged`,
  which `run_process.rs` used to build from `std::io::pipe` itself.
  `ProcSpec::on_login_path(host)` puts the host's login `PATH` first unless
  `env` sets one. Runs and the kernel both did that themselves before.
- `ProcessIo { stdin, stdout, stderr, exited, kill, pid }`:
  - the pipes are boxed `Read`/`Write`, so a remote host can hand back
    channels;
  - `exited: Box<dyn ProcessExit>` owns the program: `try_wait` (no reap),
    `wait`, `kill` and `cancel_within(grace)`. Dropping it ends the tree;
  - `kill: Arc<dyn ProcessKill>` signals it from any thread: `terminate`,
    `kill` and `interrupt`. Each signals nothing once the program is reaped.
  - `ProcessIo::output()` is `Command::output` over those, for the test
    lens's `cargo metadata`.
- `LocalProcess` maps these onto kiln-core's `ProcessTree` (`spawn`,
  `take_*`, `try_wait`, `wait`, `kill`, `cancel_within`, `id`) and
  `TreeHandle`. It adds no group or tree helper of its own.

## Interrupt: `TreeHandle::interrupt` in kiln-core

The kernel's interrupt was `libc::kill(-group, SIGINT)` in
`notebook_kernel.rs`. fe-host may not signal by itself (C5), and leaving the
call in the kernel would signal a local pid for a remote kernel. So
`TreeHandle` gains `interrupt()`: SIGINT to the group under the same
not-yet-reaped lock as `terminate`/`kill`, and false on Windows, which has
no console to send it to (the kernel already refused interrupt there).

## `which` and `login_path`: a `LoginShell` handed in

The local login `PATH` is fe-lsp's `LoginPath`. fe-host can't depend on
fe-lsp, and moving `LoginPath` here would bring its own `process_group(0)`
and group kill (C5). Its users, the language servers, are phase 6. So
`LocalProcess` takes an optional `LoginShell` (`path`, `which`):

- fe-project's `local_hosts` has a `LocalProcess` with none, which knows no
  login `PATH` and finds no bare name;
- fe-workbench's `local_hosts`, which every window and `Workbench::new`
  use, sets `run_process::SystemLoginShell`, over `LoginPath::system()`.
  This is the same pattern as its `LocalProjectFs` over fe-project's fs.

No migrated site calls `which` yet. `test_runner`'s `nextest_on_path` still
looks in the local folders, as `plan` does for all its reads (phase 6).

## Sites

- `RunProcess::start(spec, sink, runs, host, cx)`. The test runner, the
  build and the pre-commit checks pass the window's `hosts.process`. Trust
  is checked as before, before anything is spawned.
- `test_runner` reads the login `PATH` for its plan through
  `host.login_path()`.
- `Kernel::start(spec, host)`. Nothing in the app starts a kernel yet, so
  its caller will pass the window's. The watcher's own SIGTERM, poll and
  SIGKILL is now `exited.cancel_within(GRACE)` for a stop, or
  `exited.kill()` for a death. Two small changes follow:
  - the whole tree gets the grace, as `ProcessTree` gives it (it returns as
    soon as nothing of it runs), rather than only its leader;
  - the kernel is reaped before the watcher's wait for its readers rather
    than after. The wait is unchanged, and nothing signals it after the
    reap: `State::kill` is cleared once it's stopping.
- `test_lens`: `cargo metadata` runs on the window's host, as a
  `ProcessTree` (a group of its own; no console window on Windows), with
  stderr null rather than captured and dropped. As before, it isn't given
  the login `PATH`.
- `plugin_dev`: its only program is Windows' `cmd /D /C mklink /J`. It
  makes a junction in the local extensions directory, and plugins are local
  (D § 10). It also needs `raw_arg` for cmd's quoting, which a `ProcSpec`
  can't express. So it stays a local `Command`: a window's host would run it
  on the wrong machine. The card's "plugin dev builds" have no spawn site in
  this repo: a dev plugin is rebuilt by the user, and its link is watched.
- `RemoteHost` (fe-remote-client) implements `ProcessHost` by refusing,
  with `Unsupported`, until phase 6 gives it a service.

`process_group.rs` keeps everything it had: the formatter, vim filter and
agent command (cards 1c-2 and T2151) still use every function.

## Test lens manifests (T383 F1–F3, carried)

`read_targets(host, root, known)` returns the targets, the package
manifests and the stamps of what the read covered (`watched`):

- **F1.** The stamps are taken before `cargo metadata` runs. A path first
  learned from the read is recorded as missing, so it's read once more. A
  manifest changed while cargo read it therefore differs at the next sync,
  which reads again.
- **F2.** Members are cargo's `manifest_path`s, not the folders above the
  targets. A failed read keeps the members known before, so fixing the
  manifest that broke it is seen.
- **F3.** The root's `[workspace] members` are watched: each entry's
  `Cargo.toml`, and for a glob, every folder at its depth (whatever its
  name) and the folders it lists. A folder or manifest added under
  `crates/*` is seen. Limits: a glob component counts every subfolder, so
  some changes read again for nothing; `**` counts as one level.

The sync's check stats only the recorded paths. The root manifest is read
and globs expanded on the background thread, with the read.
