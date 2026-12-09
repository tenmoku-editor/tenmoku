---
task_uid: "01m90ywa55334271ga1pafsn05"
task: "T458"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Connector hands out a log handle before connect returns (Connector::log() or a handle passed in), shared with the Connect, the Failed and the Connection; crates/fe-remote-client/tests/connect_live_log.rs reads ssh-stderr and bootstrap lines through it while the fixture's connect is still blocked"
    required: true
    manual: false
  - id: "C2"
    text: "Show Log while Connecting or Installing opens the log with the lines so far, and the read-only tab updates as lines arrive (src/tests/remote_live_log.rs: a test dialer logs a line, Show Log, logs another, both show)"
    required: true
    manual: false
  - id: "C3"
    text: "After the connect ends, Show Log shows the same log as today: the Connection's while connected, the kept one after a disconnect or failure"
    required: true
    manual: false
---

# The remote connection log shows while a connect runs, not only once it has failed (T2055 review F8 rest; T1991 part 3) (Mac T2331)

# The remote connection log shows while a connect runs, not only once it has failed (T2055 review F8 rest; T1991 part 3)

Split from T1991 (rev 4), part 3. Carried **F8 (live log)** of T2055's review (codex r1, 8jdm2k). From `docs/decisions/003jbfnfs2-review-r1-scope.md`:

> F8, part (fixed in T2055): a connection's log is kept when it disconnects or is lost. Not fixed: the log while a connect runs. Connector's `Log` is private to `fe-remote-client/src/connect.rs` and comes out only in `Failed` or in the `Connection`. A live view needs connect.rs to hand out a log handle. No test: a `Connection` with a non-empty log is built only by `Connector` over the fixture binary.

Parent's test line: "lines appear before connect finishes."

`show_log` and `PillAction::ShowLog` are in crates/fe-workbench/src/remote_window.rs (~868, ~917). `Dial` gains the handle (R2 already added the token there).

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- `fe_remote_client::Log` is now public (was private to connect.rs), with `text()`, `watch()` and a hidden `note()`; `Connector::connect_logged(cancel, log, on_state)` takes the caller's handle (`connect_until` delegates with a fresh one). The handle is shared with the Connect, the `Failed` and the `Connection`.
- `Dial.log` carries the link's `live` handle; `ssh_dial` passes it to `connect_logged`. While `dialing`, `RemoteLink::log()` is the steps plus the live lines; after the end it is as before (C3). Show Log during a connect opens a tab that `follow_log` keeps current (woken by the log's watcher and by `RemoteLink::wake()` at steps, cancel and end).
- Reused: the plugin-log follow shape (`plugin_log.rs` wake channel + replace in the buffer, `show_log`'s tab).
- Test limit: GPUI runs the dial on the test thread, and the window's read of the host blocks on the connect, so a dialer can't wait on the test between lines. `src/tests/remote_live_log.rs` writes the lines to the dial's own handle (`link.live`) from the test, cancels (which fails the pending host) and lets the dial run. The blocked-connect read through the real `Connector` is `tests/connect_live_log.rs`.
- Review r1: followers are link-owned (`RemoteLink::follow`, shared `Arc<Mutex<Vec<Sender>>>`) and each attempt's `live` log forwards to them, so a tab opened earlier keeps updating across a retry. `a_line_wakes_the_following_tabs_while_the_connect_runs_and_after_a_retry` reads the wake while the connect is still Connecting (the dial can't be left pending while the test runs the executor).
- Review r2: `the_tab_follows_the_lines_of_a_pending_connect_and_of_a_retry` opens a real Show Log tab while the connect is pending (`RemoteLink::stall_dial`, test-only, drops the unrun dial and fails the host's reads) and asserts the tab's text and the Connecting pill after each line and after a retry.
