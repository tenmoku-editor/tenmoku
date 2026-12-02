# ProcessHost, part 2 (T2060, remote 1c)

Choices made moving the external formatter, the vim filter and the git CLI
sites (`git_remote.rs`, `git_blame.rs`, `git_stage.rs`) onto the window's
`ProcessHost` (D § 5), after part 1 (`52w9hwr7vm-process-host.md`).

## One capped run for the formatter and the filter

`external_format::run_process` and `vim_filter::run` were copies of each
other: stdin written on a thread, stdout and stderr read on two, each capped,
and a 5 ms poll of `stopped`/`cancel`, the cap, the leader's exit and (the
filter) a deadline, then a `SIGTERM`, 1 s sleep, `SIGKILL` thread. Both now
call `external_format::run_capped(io, input, limit, stop, deadline, reaped)`
over the `ProcessIo` the host spawned:

- the readers and the stop tell one channel what happened; the run blocks on
  it (`recv`, or `recv_timeout` to the filter's deadline), so nothing polls;
- a stop, the cap or the deadline cancels the tree with
  `ProcessExit::cancel_within(GRACE)` on a thread of its own, as before; the
  readers are left to end as the pipes close;
- once both streams end, `ProcessExit::wait` reaps it (and kills what it
  left running) on a thread of its own, which reports the exit on the same
  channel, so the run still hears a stop and the deadline (review F1: a
  filter like `exec >/dev/null 2>&1; sleep 30` used to outlive
  `filter_time_limit` that way). A stop or the deadline then kills the tree
  at once (`ProcessKill::kill`): it has closed its output, and what it says
  is dropped anyway. Before, either gave it the grace there;
- `reaped` runs once it's reaped, either way: the filter's place in `Lives`.

The stop is `external_format::Stop`: a flag set once from any thread whose
setter calls what the run left (`on_set`), so a blocked run hears it at once.
`on_own_thread` hands the formatter's work a `&Stop` (its drop sets it), and
the filter's `Run::cancel` is one. `Stop::load(Ordering)` keeps the
formatter's existing test, which reads the flag, unchanged.

## The grace

C3 drops the 1 s `GRACE` consts of both. They use fe-workbench's
`run_process::GRACE` (2 s, which runs and the kernel already use, and
`ProcessTree::GRACE` too). `vim_filter` re-exports it as `GRACE`, which its
tests import. So a stopped formatter or filter whose tree ignores `SIGTERM` is
killed 2 s later, not 1 s, and the app's quit waits up to 2.2 s, not 1.2 s,
for such a filter (accepted by the lead in r3). Nothing waits on a stopped formatter: its stop is on a
thread of its own. The formatter's `timeout_ms` (D § 11) is unchanged.

## The filter's `Lives`

It listed each command's group id, kept valid by not reaping the leader while
listed, and the quit signalled the ids and polled every 5 ms for the list to
empty. It now lists each command's `Arc<dyn ProcessKill>`, which signals
nothing once reaped, so that rule goes; the quit sends `terminate`, waits on a
`Condvar` (woken by each reap) up to `GRACE` + 200 ms, then `kill`s the rest.

## Where the host comes from

- **Vim filter**: `vim_shell` passes `self.hosts.process` to
  `run_on(host, run)`. `run(run)`, which the existing tests call, is
  `#[cfg(test)]` and runs on `crate::local_hosts().process`. `PATH` is now
  `ProcSpec::on_login_path(host)` (the same login `PATH` locally).
- **Formatter**: `HostRunner::new(host)` runs on a host, and the window's
  runner (`workbench.rs`, in scope from r3) is one over `hosts.process`. `ProcessRunner`
  stays a unit struct (the existing test builds it), a `HostRunner` on this
  machine. A bare program is still resolved with `resolve_program` and
  fe-lsp's `LoginPath` (so the relative-entry and not-runnable rules hold),
  on the host's `login_path()`. A run with no `cwd` runs in this process's
  current directory, as before, since a `ProcSpec` needs one.
- **git**: `git_remote::git_cli(host, workdir, args, envs)` runs git as
  `Command::output` did (stdin null, stdout and stderr read), and all three
  files use it. The window's host is taken where each command starts
  (`git_remote::run` and `start_remote`, `open_line_commit`, `stage_change`
  and `undo_stage`) and passed down. `ProcessTree` sets `CREATE_NO_WINDOW`,
  so `no_window` goes.

## Left for follow-ups (outside the scope)

- `git_remote::git_read(repo, args)` and `git_remote::repository(repo)` keep
  their signatures for callers outside the scope, and run on a
  `LocalProcess`: `git.rs:737` (`repository`, the git state's read) and
  `git_branch_menu.rs:111,669` (`git_read`, recent branches and a tip). They
  should take the window's host.
- `vim_filter::signal_of` is `process_group::signal_of`'s body (a std call
  under `cfg(unix)`); `process_group.rs` goes with T2151.
