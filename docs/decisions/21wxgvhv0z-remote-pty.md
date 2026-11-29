# Remote terminals and tasks, phase 7a (T2063): choices, and the scope C3 needs

The decision is `docs/decisions/j8wvgszah0-remote-development.md` (D): § 5's
`PtyHost` row, § 3, § 11 and § 13 phase 7. C1 and C2 are done in scope
(commits d46b0d1fc, c36824f88). So is the host half of C3: `shell: None`
runs the host user's login shell in the folder asked for, and the
terminal's environment and shell-integration bytes cross untouched. C3
can't be met in a real window, though. Every path from a remote window's
terminal panel to `PtyHost::open` first checks the folder on *this*
machine, and those checks are in files outside the scope. The proposal is
at the end.

## The wire (fe-remote-proto `pty.rs`)

- `ControlOp::Open(OpenTarget::Pty(PtyOpen { shell, cwd, env, size }))`.
  The reply is the existing `Opened { chan }`, then `End(Ok)`, or the
  host's error with no channel. `Opened` is unchanged because the decoder
  types channel 0's `Data` as `Opened`, and out-of-scope tests build it as
  a literal.
- On the channel, the client sends `PtyIn::{Input(bytes), Resize(size)}`.
  The host sends `PtyOut::Started { pid }` first, then `Output(bytes)`,
  then `Exited(Option<i32>)`, and ends its direction with `End(Ok)`.
- **Why an envelope rather than raw `Data`** (D § 2.2 says pty bytes go as
  raw `Data`): the resize and the exit need to reach the other end too.
  On a second conversation (resize as a channel-0 request, the exit as
  the `Open`'s late reply), the exit could overtake the last output, since
  the scheduler round-robins channels, and fe-host's `PtyStream` promises
  all the output before the exit. On one channel the order holds by
  construction. The bytes are still opaque: the server wraps them and
  never parses them, which is § 2.2's point. The cost is 2–4 bytes per
  body. One channel per pty also gives phase 9's resume (T1991) one
  stream to resume.
- The pty channel is not bulk (D § 2.4 lists the bulk channels, and a pty
  isn't one): it keeps the 1.25 MiB window, for typing latency.

## The server (tenmoku-server `pty.rs`)

- **Opening** follows fe-terminal's `LocalPty::open`: the cwd checks (a
  directory, `access(X_OK)`), `tty::Options`, `rustix_openpty::openpty`
  with the user end kept, and `tty::from_fd`. `shell: None` is alacritty's
  default: the daemon's `$SHELL`, or the passwd shell (`login -flp` on a
  macOS host), which is what a local terminal runs. sshd sets `SHELL`, and
  the daemon inherits it from the first `--stdio`. The shell starts before
  a channel is claimed, so a failed start leaves nothing behind.
- **The loop**: one thread per pty runs on alacritty's `Poller`, with the
  pty registered through `EventedReadWrite` and the channel's waker
  calling `Poller::notify`. Output is read only while the channel has the
  credit to send it. Input is taken off the channel only while less than
  64 KiB waits for the pty. So a slow client throttles the shell, a shell
  that doesn't read throttles the client, and neither blocks the other
  direction. After the child exits, the last output is read in at most 64
  reads, as fe-terminal's loop does, then `Exited` goes.
- **Resize** uses rustix's `tcsetwinsize` on the controller rather than
  alacritty's `OnResize`, which calls `process::exit` if the ioctl fails.
  That's fine in a terminal app, but not in a daemon that holds other
  sessions.
- **Lifetime**: the pty belongs to the link. If the client ends its
  direction or drops the channel, a cancel arrives, or the link is lost,
  the shell is hung up (alacritty's `Drop`: SIGHUP, then reap). D § 3 keeps
  ptys through the grace. That needs resume, which is T1991, so it isn't
  here.
- `forward::Channels` is shared: `claim(mux, bulk)` hands out dynamic
  channels to ptys and TCP forwards alike.

## The client (fe-remote-client `remote/pty.rs`)

- `RemoteHost::open` sends the `Open` once (`Retry::Never`: starting a
  shell isn't a read, D § 7), claims the channel, takes `Started`, and
  returns `PtyEnds::Stream`. That is the `PtyStream` fe-terminal's
  `StreamPty` (T2061) drives on the same `PtyLoop` as a local pty.
- Three threads serve it, and none waits on another. The channel thread
  owns the stream: it receives, hands output on through a bounded queue,
  and sends the latest resize and then the input. A writer thread writes
  output to the socketpair in order, and closes the exit socket after the
  last of it. A reader thread reads the terminal's input. `PtyControl::kill`
  stops the channel thread, and the stream drop hangs the host's shell up.
- A lost link ends the pty with no exit status, until T1991.

## Reuse

- Reused: fe-host's `PtyStream`/`PtyControl` (T2061) and fe-terminal's
  `StreamPty`, unchanged. Also `forward::Channels` (extended with `bulk`),
  `remote/mod.rs`'s `Wakeup`, and `remote/fs.rs`'s `request`, `mux_failed`
  and `ended`.
- The server's opening repeats about 25 lines of fe-terminal's
  `LocalPty::open` (`crates/fe-terminal/src/session.rs:384-461`). The
  server can't call it: `LocalPty` returns an opaque `Native` box that
  only fe-terminal can open, and fe-terminal is out of scope. A follow-up
  could have fe-terminal export a `pub fn open_native(...) -> (tty::Pty,
  OwnedFd)` that both use.
- `tests/pty_service.rs`'s `KillDaemon` repeats the one in
  `crates/tenmoku-server/tests/daemon_attach.rs:22`, and `remote_pty.rs`'s
  `served()` repeats `remote_fs.rs:44`'s `Served::wrapped`. Each crate's
  `tests/common/mod.rs` is the shared home, and it's out of scope.
- The FIFO helper (`fifo`) exists in both new test files, because they're
  in different crates.

## Tests

- `crates/tenmoku-server/tests/pty_service.rs` (C1, C3 host side):
  - `sh` output, then its exit code
  - a channel per pty
  - typed input and its echo
  - a resize seen by `stty size`
  - cwd and env
  - bad folders, and a shell that won't start
  - drop and lost link hang the shell up (SIGHUP, through a FIFO)
  - 2.4 MB of output, whole and in order, past the window
  - the login shell, via the real `--stdio` binary with `SHELL` set to a
    script, in the folder and with `TERM_PROGRAM`
- `crates/fe-remote-client/tests/remote_pty.rs` (C2, C3 client side), all
  over `Delayed` at 10 ms each way:
  - typed input echoes
  - the exit socket closes only after the last output, with the code
  - a resize
  - a task-shaped `sh -c` in the project folder with the terminal's
    `TERM`/`TERM_PROGRAM` and an OSC 133 mark crossing byte for byte
  - a missing folder fails the open
  - `kill` hangs the remote shell up
  - a lost link ends with no status

  These drive the `PtyStream` directly, not `fe_terminal::Terminal`:
  fe-remote-client has no fe-terminal dev-dependency, and its `Cargo.toml`
  is out of scope. fe-terminal's `tests/pty_host.rs` already drives
  `StreamPty` over a socketpair `PtyStream`. These tests hold
  `RemoteHost`'s stream to the same contract.
- Checked: `cargo test --no-fail-fast` on tenmoku-server,
  fe-remote-client and fe-remote-proto. Everything passes except
  `daemon_attach::the_daemon_exits_its_linger_after_its_last_session`,
  which is flaky at the base commit 98d6fbc too: 6 of 12 runs failed at
  `daemon_attach.rs:355`, where the socket still exists right after the
  daemon exits. Also clippy `--all-targets -D warnings` on the three
  crates, for macOS and for `x86_64-unknown-linux-musl`.

## The scope C3 needs (blocked here)

In a remote window, `launch.root` (a host path) reaches the terminal
panel as its `cwd` (`workbench_chrome.rs:1820`). From there, three things
stop a terminal or task from reaching `RemoteHost::open`, and one more
breaks D § 11:

1. **`crates/fe-terminal-view/src/view.rs:169`**: `TerminalView::new`
   fails unless `std::fs::metadata(cwd)` says it's a directory *here*.
   This is the check T2061's notes left for phase 7.
2. **`crates/fe-workbench/src/terminal_panel.rs`**:
   - `add_in`'s `dir.is_dir()` (`:623`) and the OSC 7 cwd's `is_dir`
     (`:633`) both check locally.
   - `start_dir` (`:1745`) falls back to this machine's `$HOME`, which
     the host won't have.
   - `task_options` (`:1621`) and `debuggee_options` (`:1653`) check the
     task's folder with `std::fs::metadata`.
   - `shell()` (`:1589`) sends the `terminal.shell` setting, a program on
     this machine, to the host.
3. **D § 11, "Typing never awaits the network"**: `TerminalView::fit`
   (`view.rs:389`) calls `Terminal::spawn_on` from prepaint, on the UI
   thread. For a remote host that's a round trip, plus the shell's start.

Proposed (rev 3):

- **`crates/fe-terminal-view/src/view.rs`**:
  - `TerminalView::new` keeps its check for this machine's ptys. A view
    whose host is remote skips it, because the host's `open` checks the
    same thing and fails the same way. Concretely:
    `set_pty_host(host, remote: bool)`, or a `new_on(host, remote, …)`.
  - For a remote host, `fit` runs `spawn_on` on a background task and
    takes the terminal (or the error, emitted as now) when it lands.
- **`crates/fe-workbench/src/terminal_panel.rs`**: the panel gets the
  window's remoteness. Pass `TerminalPanel::new(…, remote)` from
  `workbench.rs:557`, fixed for the window's life like `Dock::is_remote`
  (T2058). In a remote window:
  - the `is_dir` filters ask the window's `FsHost::stat`, or are skipped
    (the open then fails as it would for a missing folder);
  - `start_dir` falls back to the project root, not the local `$HOME`;
  - `task_options` and `debuggee_options` skip their local check;
  - `shell()` is `None`, so the host's login shell runs.
- **`crates/fe-workbench/src/workbench.rs`**: the one argument at `:557`.
- **`crates/fe-workbench/src/tests/`**: a new test file. A remote window
  whose `HostSet.pty` records each open, with a project root that
  doesn't exist on this machine, opens its terminal and a task through
  that host: login shell, root as cwd, the task's command and env. (The
  host-set test pattern of `tests/host_set.rs`.)
- Optional: `crates/fe-remote-client/Cargo.toml`, a dev-dependency on
  fe-terminal, so `remote_pty.rs` can also run a `fe_terminal::Terminal`
  through `spawn_on(&RemoteHost, …)`.

## C3 as built (rev 3)

The respec approved the list above. It's built as written, with
`TerminalView::new_on` as the seam:

- **The view** (`fe-terminal-view/src/view.rs`):
  - `TerminalView::new_on(options, style, pty, remote, …)`. `new` is
    `new_on(…, LocalPty, false, …)`, so its callers and tests are
    unchanged. A `remote` view doesn't check its cwd here: the host's open
    fails for a folder it hasn't.
  - A remote view's `fit` runs `Terminal::spawn_on` on the background
    executor (D § 11). The session, or the `Exited(None)` of one that
    couldn't start, lands when it's done. A resize that came meanwhile is
    applied as it lands.
  - The local path runs as before: synchronously, in prepaint.
  - `set_pty_host` stays for callers that only swap the host.
- **The panel** (`fe-workbench/src/terminal_panel.rs`): `TerminalPanel::new`
  takes `remote`, which `workbench.rs` passes from the window's location,
  fixed for its life. In a remote window:
  - `is_dir_here` doesn't filter `add_in`'s folder or the OSC 7 cwd;
  - `start_dir` is the project root, not this machine's `$HOME`;
  - `task_options_for` and `debuggee_options` skip the local check;
  - `shell()` is `None` (the host user's login shell), even when
    `terminal.shell` is set;
  - `new_view` builds its views with `new_on(…, remote)`.

  `task_options(task, scrollback)` keeps its signature for its callers in
  `task_run_tests.rs` and `pre_commit_checks.rs`.
- **Tests**:
  - `crates/fe-workbench/src/tests/remote_pty_window.rs`: a window on
    `ssh://neon/tenmoku-remote-test-host/home/me/app`, a root this machine
    hasn't. Its pty host records each open and then runs it in a temp
    folder that stands in for the host's. Three tests:
    - the terminal opens with the login shell (`None`, though
      `terminal.shell` is set), the root as cwd, and `TERM_PROGRAM`/`TERM`;
    - a shell task opens as `sh -c` in its subfolder, with its env;
    - an argv task opens as its program.

    Each session starts.
  - `crates/fe-remote-client/tests/remote_pty.rs` gains two tests that run
    a real `fe_terminal::Terminal` over `RemoteHost` (fe-terminal is now a
    dev-dependency):
    - typed input is answered in the grid, and the exit code arrives;
    - a remote shell's OSC 7 cwd and OSC 133 prompt mark reach the
      terminal's shell state.

Known limits, not in this card:

- `pre_commit_checks.rs:700` still runs `task_options`'s local check. In a
  remote window that would refuse a host-only folder. Pre-commit checks in
  remote windows belong with remote git (phase 8).

## Review round 1 (codex 7py82h)

- **F1 (high), fixed.** A cancel or a lost link went unseen while input
  backpressure kept the channel unread. The pump now holds the stream's
  `StopSignal`. A watcher thread (as `Relay`'s) turns it into a
  `Poller::notify`, and each step checks it first. Tests:
  `dropping_the_channel_hangs_up_a_shell_whose_input_is_full` and
  `a_lost_link_hangs_up_a_shell_whose_input_is_full`. Both hang to the
  30 s limit without the check.
- **F2 (medium), fixed.** After a stop at the hold, no receive waker was
  set. `take_input` now says whether it stopped for the hold, and `step`
  takes more as each write makes room, until the channel is empty
  (waker set) or the pty is full (writable interest). Test:
  `input_past_the_hosts_hold_all_reaches_a_shell_that_echoes_nothing`
  (300 KB, raw, no echo).
- **F4 (low), follow-up.** The copies are listed above under Reuse.
- **F3 (medium), blocked: it needs `crates/fe-terminal-view/src/input.rs`.**
  Keys, pastes and composed text typed while a remote view's session
  opens are dropped by `key_down` (`input.rs:195`, no terminal: return),
  `paste_text` (`:261`) and `write` (`:282`). Proposed (rev 4):
  - `view.rs`: while a remote open is in flight, `opening: Option<Vec<u8>>`
    holds the bytes. `started` writes them with `terminal.input` in order
    once the session lands, and drops them if it fails, or if the view
    goes first.
  - `input.rs`: with no session but an open in flight:
    - `key_down` encodes keys against a fresh terminal's modes (the
      defaults: no session has set any) and writes them;
    - `paste_text` encodes unbracketed (the default);
    - `write` appends to `opening` instead of returning.

    Vi mode and the history suggestion need a session, so they stay off
    until then.
  - New `crates/fe-terminal-view/tests/remote_open.rs`: a view on a pty
    host whose open waits on the test. Typing, a paste and composed text
    before the open completes reach the pty in order once it does. A
    failed open drops them.

  (A pipelined `RemoteHost::open`, which returns before the host
  answers, would avoid this, but it breaks `PtyIo.pid`. `started_pid` and
  the debugger's `runInTerminal` reply rely on the real pid once a
  session exists.)

## F3 as built (rev 4)

- `view.rs`: `opening: Option<Vec<u8>>` is `Some` from the moment a
  remote view's `fit` queues its open. `started` takes it: on success the
  held bytes go to `terminal.input` in one write, ahead of anything typed
  after; on failure they're dropped with the `Exited(None)`. A view
  dropped first drops them with it.
- `input.rs`: with no session but an open in flight, `write` appends to
  the hold. `key_down` goes to `key_down_opening`, which encodes against
  a fresh terminal's modes (`Modes::default()`), and pastes there are
  unbracketed. Composed text commits through `write`, so it's held too.
  Vi mode, copy and the history suggestion wait for the session.
- `crates/fe-terminal-view/tests/remote_open.rs` uses a `LocalPty` view
  marked remote, put into an already open window so the test's own draw
  starts the open. GPUI's test executor runs the queued open only when
  the test lets it, so keys dispatched with `Window::dispatch_keystroke`
  (which doesn't run it) arrive while it's in flight:
  - typed keys, a paste and a composition reach the shell in order once
    it lands (`got[echo pasted日本]`). The test fails when the held bytes
    aren't delivered;
  - input before an open that fails is dropped, and the view emits
    `Exited(None)`.
