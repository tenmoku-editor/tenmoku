---
task_uid: "01m8xg20zb2epcbk6w00d0yx4h"
task: "T515"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "Regression test tests::remote_hang_up::disconnect_hangs_up_the_link_while_a_watch_holds_it (new src/tests/remote_hang_up.rs, base API only): a remote window connected through set_dialer over an in-process tenmoku_server::serve session, with the window's tree watch live; after the pill's Disconnect the server thread ends (its JoinHandle is_finished within a bounded wait). At base it fails on a bare assert!."
    required: true
    manual: false
  - id: "C2"
    text: "A hang-up that works through a shared reference: Mux::hang_up(\u0026self) made public, or Connection::shutdown(\u0026self) over it, so a clone of Arc\u003cConnection\u003e held elsewhere no longer keeps the mux up"
    required: true
    manual: false
  - id: "C3"
    text: "RemoteLink::disconnected calls it before Conn::disconnected, on Disconnect, on a failed or overtaken connect and when the last window on the host closes; a watch, a forward and a read in flight on the Conn then end with LinkError (crates/fe-remote-client/tests/conn_shutdown.rs)"
    required: true
    manual: false
  - id: "C4"
    text: "The kept connection log (F8 part 1, already on main) still reads the same after a Disconnect: ssh's stderr and the bootstrap transcript, then how it ended"
    required: true
    manual: false
---

# Disconnect hangs up a remote link even while a watch or forward still holds the connection (T2055 review F2; T1991 part 1)

# Disconnect hangs up a remote link even while a watch or forward still holds the connection (T2055 review F2; T1991 part 1)

Split from T1991 (rev 4), part 1. Carried finding **F2 (high)** of T2055's review (codex r1, 8jdm2k), from `docs/decisions/003jbfnfs2-review-r1-scope.md`:

> Disconnect leaves the mux up while a watcher holds `Arc<Connection>`. Files needed: `crates/fe-remote-proto/src/mux/mod.rs` (`hang_up` is private; `close` takes `self`) or `crates/fe-remote-client/src/remote/conn.rs`. Proposed fix: a `Conn::shutdown()` / `Mux::hang_up(&self)` that `RemoteLink::disconnected` calls before `conn.disconnected()`. Test with a live watch.

## The defect
`RemoteLink::disconnected` (crates/fe-workbench/src/remote_window.rs) calls `Conn::disconnected`, which only drops the Conn's own `Arc<Connection>`. A watch thread (remote/watch.rs), a forward (remote/forward.rs) or a call in flight holds another clone, so the mux, the ssh child and the server session stay up after the user chose Disconnect.

## The fix
A hang-up callable through `&self`, run first by every path that ends a link on purpose. `Connection` is in crates/fe-remote-client/src/connect.rs, `Mux::close(self)` and the private `hang_up` in crates/fe-remote-proto/src/mux/mod.rs.

## Tests
- Regression: `src/tests/remote_hang_up.rs`, declared from `src/tests/mod.rs`, base API only. Build the session in the new file as `tests::remote_window`'s private `session` does (`tenmoku_server::serve` on one end of a `UnixStream::pair`, `Connection::over` on the other) and keep the server thread's `JoinHandle`; a remote window's tree already holds a watch. Reuse `tests::remote_window`'s `pub(super)` helpers (`app`, `open_window`, `connect`), which exist at base; don't edit that file. First failing check is a bare `assert!`.
- New-API test: `crates/fe-remote-client/tests/conn_shutdown.rs`.
- Note T2308 (ready) also changes `mux/mod.rs`; whichever lands second rebases.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- `Mux::hang_up(&self)` made public; `Connection::shutdown(&self)` and `Conn::shutdown(&self)` sit over it. `RemoteLink::disconnected` calls `conn.shutdown()` before `conn.disconnected()`, which covers Disconnect, failed/overtaken connects (via `disconnected`, or `Connection::close` for an overtaken one) and the last window closing.
- Reused `tests::remote_window`'s `app`, `window_on`, `choose`, `draw`, `neon`; the new file builds its own session because `session` there is private and records no server `JoinHandle`.
- Duplicate fixture (review F2, AGENTS.md rule 4): `served()` in `crates/fe-remote-client/src/remote/fs.rs` (tests module) copies `served()` in `crates/fe-remote-client/src/remote/forward/tests.rs:12`; `tests/common/mod.rs:228` (`Served`) and `crates/fe-remote-client/tests/remote_pty.rs:42` build the same in-process session too. They should share one fixture in the crate's test support. It is out of this card's scope: any new-API test must sit in an inline `mod tests` of a src file (the regression overlay copies `tests/` and `*/tests.rs` files onto the base, where `Conn::shutdown` doesn't exist), and the existing copies sit in overlaid files. A follow-up should move the session fixture into a `#[cfg(test)]` module of `fe-remote-client/src` that both unit tests use.
