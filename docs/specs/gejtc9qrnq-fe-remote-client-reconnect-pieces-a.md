---
task_uid: "01m9fw58qtw0edbtgejtc9qrnq"
task: "T900"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Connector takes an optional resume (session token and each stream channel's recv_next) and sends it as Hello.resume; the Connection says whether it resumed that session or got a fresh one (tests/reconnect.rs over the in-process server: same token after a drop resumes, a stale token is fresh)"
    required: true
    manual: false
  - id: "C2"
    text: "A GPUI-free Backoff (src/reconnect.rs) gives waits of 1, 2, 4, 8, 15 s, then 30 s each, until the grace from the drop is over, then none; pause() and resume() for a waiting sign-in prompt; unit tests on a fake clock"
    required: true
    manual: false
  - id: "C3"
    text: "A reconnect runs the whole Connector path, so a host whose server is missing or another build reinstalls (State::Reinstalling, Uploading) before the handshake (fixture transport test)"
    required: true
    manual: false
  - id: "C4"
    text: "Conn tells a resumed connection from a fresh session (its Epoch or the reconnected call says which), for the window and the stream owners"
    required: true
    manual: false
---

# fe-remote-client reconnect pieces: a Connector that resumes a session by token, and the backoff schedule to the grace (remote phase 9, D § 7) (Mac T2334)

# fe-remote-client reconnect pieces: a Connector that resumes a session by token, and the backoff schedule to the grace (remote phase 9, D § 7)

Split from T1991 (rev 4), part 6: the parent's "connection state machine in fe-remote-client (heartbeat, ssh keepalive, backoff)" and "version-mismatch re-deploy on reconnect", GPUI-free half. The window's wiring is part 7.

Already on main: the heartbeat and lost detection (fe-remote-proto heartbeat.rs, `Mux::lost`), ssh's `ServerAliveInterval=15`/`CountMax=3` (`ssh::OPTIONS`), `Conn::reconnected` with reads retried once and writes never (remote/conn.rs), and the server's session re-attach. D § 7 "Backoff": 1, 2, 4, 8, 15 s, then every 30 s, until the session's grace ends; each attempt a fresh ssh with `Hello.resume = Some(token)`; a pending askpass prompt pauses it.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- `Connector::connect_resuming` takes the `Resume`; `connect_logged` is it with
  `None`, so `Connector`'s fields and callers outside the crate are unchanged.
  `Connection::resumed` says what the server did with it.
- `Conn::reconnected` returns whether the new connection is on the same
  session as the one before (by token). `Conn::fresh_sessions` (also in
  `Epoch`) counts the fresh ones, for a stream's owner that looks later.
- `Backoff` takes the time from its caller. It gives no wait that would end at
  or after the grace does, as the server has dropped the session by then; the
  caller waits out `left` before giving up. Paused (`is_paused`), it gives no
  wait and keeps its place; the grace runs on, as the server's does.
- Reused: the existing `Connector` bootstrap and reinstall path,
  `fe_remote_proto`'s `Resume`/`StreamOffset` and `ManualClock`, and the tests'
  `common` fixtures. `tests/reconnect.rs` adds an in-process transport, as
  `common::Served` serves one session that ends with its link and bypasses the
  `Connector`.
- For the window's wiring (part 7): the server resumes only a session it has
  seen lose its link (`tenmoku-server/src/server.rs`, `Shared::accept`). An
  attempt made while it still holds the old link as attached gets a fresh one.
