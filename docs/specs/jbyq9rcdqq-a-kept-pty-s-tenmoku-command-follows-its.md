---
task_uid: "01m9nmeaksm6tt0tjbyq9rcdqq"
task: "T537"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "tenmoku-server test shim_resume: a pty kept through a link drop and resumed on a new link within the grace runs the tenmoku shim, and the open request arrives on the new link"
    required: true
    manual: false
  - id: "C2"
    text: "The same test: after the grace expires, the shim from that pty fails with its normal error within a bounded time, never hangs"
    required: true
    manual: false
---

# A kept pty's tenmoku command follows its session to the new link after a reconnect (T2333 F5) (Mac T2488)

## Problem (T2333 review round 4, F5, recorded as a Known limit on C2)

T2333 keeps a session's ptys through the reconnect grace and resumes them on the next link. The
in-terminal `tenmoku` command (the open shim) talks to the server over a shim socket that is per
link. After a reconnect the kept pty's shell still points at the old link's socket, so `tenmoku foo`
typed in a resumed terminal fails.

## Fix

Make the shim endpoint a resumed pty can reach follow the session, not the link: either the shim
socket is per session and survives the grace, or the server re-points the kept pty's shim path at the
new link on resume. The pty's environment is fixed at spawn, so the path it holds must stay valid.

## Tests

A new test file in crates/tenmoku-server/tests/: open a session, spawn a pty, drop the link, resume
on a new link within the grace, run the shim from the kept pty and assert the open request arrives on
the new link. A second case: after the grace expires the shim fails with its normal error, not a hang.

## Implementation notes

- The shim (socket, accept thread, `Shim`) is now per session: `Session.shim` in server.rs. A link
  `attach`es its mux and `detach`es (by connection number, so a newer link isn't cleared) when lost;
  requests while detached fail at once ("the window is reconnecting"). The socket goes when the
  session expires (`Shim::stop`, also on Drop), so past the grace the command's connect fails.
- Reused: `common::{run_daemon, serve_client, wait_within}` in tests. `shim_resume.rs` has its own
  small `open`/`folder` since `pty_resume.rs`'s equivalents are private to that file; sharing them
  means moving them into `tests/common/mod.rs`, outside this scope (pty_resume.rs:49, :76).
