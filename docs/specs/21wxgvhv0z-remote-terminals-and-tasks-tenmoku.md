---
task_uid: "01m7x6f8jt20q5h521wxgvhv0z"
task: "T2063"
rev: 4
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "The server opens a pty with alacritty_terminal's tty in the session, on its own dynamic channel, and relays resize; crates/tenmoku-server/tests/pty_service.rs runs `sh` and reads its output"
    required: true
    manual: false
  - id: "C2"
    text: "RemoteHost's PtyHost is an EventedPty fed by the channel through a socketpair, so PtyLoop runs unchanged; crates/fe-remote-client/tests/remote_pty.rs types a command and reads the echo over the `Delayed` transport"
    required: true
    manual: false
  - id: "C3"
    text: "A remote terminal starts the host user's login shell in the project folder with Tenmoku's shell integration intact, and tasks run in it as locally"
    required: true
    manual: false
---

# Remote terminals and tasks: tenmoku-server's pty service and a RemoteHost PtyHost feeding fe-terminal through a socketpair, opening the host's login shell in the project folder (remote 7a)

# Remote terminals and tasks (remote 7a)

D § 5 (PtyHost row), § 3 (the server links alacritty_terminal's tty), § 11 (keystrokes async, no local echo prediction in v1), § 13 phase 7. Design § 5 (Terminals).
Pty output resume, the 1 MiB buffer and the "Output was lost" reset are T1991. The remote `tenmoku` shim is card 7b.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

The choices, the reuse, the tests and the scope C3 still needs are in
`docs/decisions/21wxgvhv0z-remote-pty.md`. In short:

- C1: `Open{Pty}` (fe-remote-proto `pty.rs`) and tenmoku-server `pty.rs`.
  The shell runs on alacritty_terminal's tty, opened as fe-terminal's
  `LocalPty` opens one, on a non-bulk dynamic channel. Output, input,
  resize and the exit go in `PtyIn`/`PtyOut` on that one channel, so the
  exit can't overtake the output. Tested in `tests/pty_service.rs`.
- C2: fe-remote-client `remote/pty.rs`. `RemoteHost::open` returns
  `PtyEnds::Stream`, a socketpair fed by the channel, which fe-terminal's
  `StreamPty` drives on the unchanged `PtyLoop`. Tested in
  `tests/remote_pty.rs` over `Delayed`.
- C3: the host half is done and tested (login shell in the folder, the
  terminal's env and OSC bytes untouched, task-shaped commands). A real
  remote window still checks the terminal's and the task's folder on this
  machine, falls back to the local `$HOME`, sends the local
  `terminal.shell` setting, and opens on the UI thread. The fixes are in
  fe-terminal-view `view.rs` and fe-workbench `terminal_panel.rs`, which
  are out of scope: blocked for a respec (proposal in the decision file).
- Reused: fe-host's `PtyStream`/`PtyControl` and fe-terminal's
  `StreamPty` (T2061), `forward::Channels` (now `claim(mux, bulk)`),
  `remote::Wakeup`, and `remote::fs`'s `request`/`mux_failed`/`ended`.
  The copies that should be shared are listed with file:line in the
  decision file.

### Rev 3 (C3)

- The view: `TerminalView::new_on(…, pty, remote, …)`. A remote view
  skips the local cwd check, and opens its pty on the background executor
  (D § 11).
- The panel takes `remote` from the window. In a remote window it doesn't
  check folders here, starts in the project root, runs tasks without a
  local check, and runs the host user's login shell, not `terminal.shell`.
- Tested in `fe-workbench/src/tests/remote_pty_window.rs`, and in
  `remote_pty.rs`'s two `fe_terminal::Terminal` tests. Details:
  `docs/decisions/21wxgvhv0z-remote-pty.md`, "C3 as built".
