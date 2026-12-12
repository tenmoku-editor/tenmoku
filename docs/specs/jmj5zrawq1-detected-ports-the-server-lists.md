---
task_uid: "01m7x6fcb8v01y0ajmj5zrawq1"
task: "T2066"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Every 2 s the server reports loopback and wildcard TCP listeners owned by the session's process tree: from /proc/net/tcp{,6} plus /proc/\u003cpid\u003e/fd on Linux (port_detect_linux.rs) and `lsof -nP -iTCP -sTCP:LISTEN` on macOS (port_detect_macos.rs), each test starting a listener in a child"
    required: true
    manual: false
  - id: "C2"
    text: "A first appearance raises \"Port 5173 is listening on neon\" with Open in Browser (forward, then open http://localhost:\u003clocal\u003e) and Forward; remote.auto_forward `forward` forwards without asking and `off` stays silent (crates/fe-workbench/src/tests/remote_port_toast.rs) — at the entity level, RemotePorts over a reports channel and a test Forwarder; the window wiring is T2490"
    required: true
    manual: false
  - id: "C3"
    text: "A port given to RemotePorts::declare is forwarded when it appears whatever remote.auto_forward says (the declaring key on tasks and launch entries is T2491)"
    required: true
    manual: false
---

# Detected ports: the server lists listening TCP sockets of the session's process tree every 2 s (Linux /proc, macOS lsof), the client offers them in a toast, and task-declared ports forward on their own (remote 10b)

# Detected ports (remote 10b)

D § 8 ("Sources": detected), § 13 phase 10 ("detection: Linux /proc; macOS lsof path on macOS" — hence not linux-ok). Design § 6 (Detection).
How a run or task configuration declares a port is not specified by D or the design: use the existing run/task configuration's field if one exists, else stop and ask the lead.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Lead decision 12-12 (the two blocked questions)

Split, not widened (the card stays m). This card lands the server's detection, the wire, the client subscription and `remote_ports::RemotePorts` with its `declare` mechanism, tested at the entity level; `remote_ports` keeps its `dead_code` allow outside tests. The window wiring in `remote_window.rs` (question 2) is T2490. The `ports = [...]` key on tasks and launch entries in the `remote.ports` forms (question 1, your proposal, accepted) is T2491, after T2490.
