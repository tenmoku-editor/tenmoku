# PtyHost, phase 1d (T2061): choices, and the scope C3 needs

The decision is `docs/decisions/j8wvgszah0-remote-development.md` (D), § 5's
`PtyHost` row and § 13 phase 1d. C1 and C2 are done in scope (commit
81a526e0a). C3 can't be: every path from the window's `HostSet` to a
terminal's spawn crosses files outside the scope. The proposal is at the end.

## The shape (C1)

`fe-host/src/pty.rs`, std types only, since fe-host's `Cargo.toml` (out of
scope, and meant to stay light) has no alacritty_terminal, rustix or polling:

- `PtyHost::open(shell, cwd, env, size) -> io::Result<PtyIo>`, with
  `shell: Option<(String, Vec<String>)>` (`None` is the host's login shell),
  `env: HashMap<String, String>` (what the child's environment gets over the
  one it inherits) and `size: PtySize` (rows, cols, cell pixels).
- `PtyIo { pid, ends }`, where `ends` is one of:
  - `PtyEnds::Native(Box<dyn Any + Send>)`: a pty this machine opened, which
    only the code that opened it can drive. This is the local impl's.
  - `PtyEnds::Stream(PtyStream)` (Unix): the remote shape (D § 5). `io` is one
    end of a socketpair that carries the output read and the input written
    (D's `read` and `write`). `exited` is a second socket, readable once the
    shell has exited (D's `exited`). `control: Box<dyn PtyControl>` handles
    `resize`, `exit_status` and `kill`. The host's side writes all the
    output before it says the shell exited.

**Why `Native` is opaque.** The local impl has to be today's path (C1), and
that path ends in alacritty's `tty::Pty`. That pty reads and writes its
controller fd, resizes it with `TIOCSWINSZ`, hears the child's exit through
its own private SIGCHLD pipe (no accessor), and hangs up and reaps on drop.
None of that can be described in std terms without driving the child some
other way, which would be a behaviour change: a second SIGCHLD pipe, a
`pidfd` or `kqueue` exit watch, or a thread that waits. On Windows a ConPTY
has no fds at all. So the local impl hands its `tty::Pty` back opaquely,
and fe-terminal, which opened it, downcasts it. A `Native` that some other
code opened fails the spawn with `InvalidInput`.

## The local impl and the session (C1, C2)

- **`fe_terminal::LocalPty`** (`session.rs`) holds the code that was inline in
  `spawn_hearing`, moved as it was: the cwd checks (a directory, which the
  user can enter), `tty::Options`, `rustix_openpty` plus `tty::from_fd` with
  the user end kept, and `tty::new` on Windows. It returns `Native` with the
  pty and the user end.
- **`Terminal::spawn_on(host, options, size, tap)`** opens through `host`.
  `spawn` and `spawn_tapped` keep their signatures and call it with
  `&LocalPty`, so the 13 test files under `crates/fe-terminal/tests` and
  `fe-terminal-view`'s `fit` (all out of scope) build unchanged.
  `spawn_hearing` takes the host too. The session still adds `TERM`,
  `COLORTERM` and `TERM_PROGRAM` to `env` before it opens.
- **`Parts::start<P>`** is the old tail of `spawn_hearing`, made generic over
  the pty: `PtyLoop::new`, the taps, and the reaper thread, which drops what
  the session holds (the user end, or `()`) after the loop has joined. A
  `Native` runs `PtyLoop<tty::Pty>`, exactly as before. A `Stream` runs
  `PtyLoop<StreamPty>`.
- **`StreamPty`** implements alacritty's `EventedReadWrite`, `EventedPty` and
  `OnResize` over a `PtyStream`:
  - `io` is registered under the loop's data key and `exited` under its
    child key.
  - A byte on `exited`, its end, or an error there is the exit, with
    `control.exit_status()`.
  - A resize goes to `control.resize`.
  - Dropping it (the reaper does, as it drops a local pty) calls
    `control.kill()`.

  The two keys are 0 and 1, alacritty's. `pty_loop.rs` (out of scope) has
  them as private consts, so `session.rs` declares them again with a note.

`crates/fe-terminal/tests/pty_host.rs` runs `/bin/sh` through `LocalPty`
(output and exit code) and through `StreamHost`, a fake whose shell runs on
pipes pumped through a socketpair, as a remote host's connection will feed
one. Through the fake it checks output and exit code, input, a resize
reaching the host, and that dropping the terminal hangs the shell up
(SIGHUP). No test sleeps: they wait on channels with a deadline.

Checked: `cargo test -p fe-terminal -p fe-host`, clippy `--all-targets` on
both, and `cargo clippy -p fe-terminal -p fe-host --tests --target
x86_64-pc-windows-msvc -- -D warnings`.

## Not here

- Remote ptys, the `tenmoku` shim, and resuming a pty after a cut (phases 7
  and 9).
- The checks that stay on this machine. `TerminalView::new` checks the cwd
  with `std::fs`, and so do the panel's `start_dir` and `task_options`. For a
  remote window those are the host's to answer, which is phase 7's job.

## The scope C3 needs (blocked here)

C3 says terminals and tasks open through the window's `HostSet`. Tasks need
nothing of their own: `task_run.rs` calls `TerminalPanel::add_task`, and that
ends in `new_view`, where every session's view is made (shells, tasks, lanes
and debuggees alike). So the panel needs the window's pty host, and each view
it makes needs to spawn on it. Adding a `pty` field to `HostSet` (fe-host
`lib.rs`, in scope) breaks every `HostSet` literal, and those are all out of
scope:

1. **`crates/fe-project/src/fs_ops/host.rs`**: `local_hosts()` builds the
   set, but fe-project can't build `LocalPty`. It doesn't depend on
   fe-terminal and shouldn't (alacritty). Proposed: `local_hosts(pty:
   Arc<dyn PtyHost>)`. Its callers are `crates/fe-project/tests/fs_host_tree.rs:437`,
   which would pass a stub host that refuses to open, and fe-workbench's
   `local_hosts` (item 4).
2. **`crates/fe-remote-client/src/remote/mod.rs`**: `host_set()` gains
   `pty: Arc::new(self.clone())`, with `impl PtyHost for RemoteHost` failing
   `Unsupported` until phase 7.
3. **`crates/fe-workbench/src/tests/host_set.rs`**: its `hosts()` literal
   gains `pty: self.inner.pty.clone()`.
4. **`crates/fe-workbench/src/workbench.rs`**:
   - `local_hosts()` passes `Arc::new(LocalPty)`.
   - `:534` passes `hosts.pty.clone()` to `TerminalPanel::new`.

   Re-roots keep `hosts`, as now.
5. **`crates/fe-terminal-view/src/lib.rs`**: re-exports `LocalPty` and
   `PtyHost`, as it already re-exports fe-terminal's other types for the
   workbench, so that fe-workbench can name them. The alternative is adding
   fe-terminal to fe-workbench's `Cargo.toml`.
6. **`crates/fe-terminal-view/src/view.rs`**: `TerminalView` holds an
   `Arc<dyn PtyHost>`, which is `LocalPty` from `new` (so its 10 test
   callers don't change), plus a `set_pty_host`. `fit` calls
   `Terminal::spawn_on(&*host, …)`.

`terminal_panel.rs` then only passes the host through: it gains a field, a
`TerminalPanel::new` argument, and one `set_pty_host` call in `new_view`.
That stays within the spec's note for the cards that share the file.
`task_run.rs` needs no change.

**C2's wording.** "Session::spawn takes the PtyHost" is met by `spawn_on`.
`spawn` and `spawn_tapped` are kept as the local host's. Making `spawn`
itself take a host would also touch the 13 `crates/fe-terminal/tests/*.rs`
files that call it, and `view.rs`. I recommend keeping `spawn_on`.

## C3 as built (rev 4)

The respec approved the list above, and the change is as written there:

- **The set.** `HostSet.pty` is `Arc<dyn PtyHost>`. fe-project's
  `local_hosts(pty)` takes the pty host from its caller.
- **The workbench.** fe-workbench's `local_hosts` gives fe-project's
  `local_hosts` this machine's `LocalPty`. `Workbench::with_hosts` hands
  `hosts.pty` to `TerminalPanel::new`.
- **The panel and the view.** `TerminalPanel` keeps the host, and `new_view`
  calls `TerminalView::set_pty_host` on the view it makes, on both paths: the
  usual one and the `/` fallback. A view's host is `LocalPty` until that
  call, and `fit` spawns with `Terminal::spawn_on`. Tasks reach `new_view`
  through `add_task`, so `task_run.rs` is unchanged.
- **The remote set.** `RemoteHost` implements `PtyHost`, and every open fails
  `Unsupported` until phase 7. `RemoteHost::host_set` holds it as `pty`. The
  fe-workbench test host set passes its inner set's `pty` through.
- **Exports.** fe-terminal re-exports `fe_host::PtyHost`. fe-terminal-view
  re-exports `LocalPty` and `PtyHost` for the workbench.

**Reuse.** Three pty hosts refuse every open: fe-host's test `Nowhere`
(extended, and already a stand-in for watch and search), fe-project's test
`NoPty` in `fs_host_tree.rs`, and `RemoteHost`'s. Each is a one-line
`Err(Unsupported)` in a different crate's tests or impl. A shared refusing
host would mean a new public item in fe-host that only tests need, so it was
left out.

**Tests.** The fe-host, fe-terminal, fe-terminal-view and fe-project tests
pass, as do the fe-workbench terminal, task, host-set and debug tests. The
fe-terminal-view `mouse` tests time out under a parallel run but pass alone.
fe-remote-client's `tests/port_forward.rs` fails at main too (1 or 2 of its
tests, a different pair each run), so that failure predates this change.
