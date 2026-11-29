---
task_uid: "01m7x6f6btq2bqcjp1r4176h3z"
task: "T2061"
rev: 4
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "C1: `PtyHost::open(shell, cwd, env, size) -\u003e PtyIo{read, write, resize, exited, kill}` in fe-host; the local impl is today's rustix_openpty + tty::from_fd path from session.rs"
    required: true
    manual: false
  - id: "C2"
    text: "C2: Session::spawn_on takes the PtyHost (spawn and spawn_tapped stay as the local host's); crates/fe-terminal/tests/pty_host.rs runs a shell through the local impl and through a socketpair-fed EventedPty fake (the shape the remote impl will use, D § 5)"
    required: true
    manual: false
  - id: "C3"
    text: "C3: Terminals and tasks (task_run.rs -\u003e terminal.add_task) open through the window's HostSet (HostSet.pty; RemoteHost's PtyHost fails Unsupported until phase 7); existing fe-terminal, fe-terminal-view, fe-project and terminal panel tests pass"
    required: true
    manual: false
---

# PtyHost with a local impl: fe-terminal's Session::spawn opens its pty through the trait, and terminals and tasks get it from the window, no behaviour change (remote 1d)

# PtyHost (remote 1d)

D § 5 (PtyHost row: PtyLoop is already generic over EventedPty + OnResize, with FakePty), § 13 phase 1d.
terminal_panel.rs is in the scope of ready T1595, T1596, T1597, T1813 (and blocked T1975): keep the change there to passing the host through.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).
