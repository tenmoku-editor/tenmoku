---
task_uid: "01m9hs90b1qss85p3caghhsvee"
task: "T906"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A lost link (EOF, or two missed pongs) moves every window on the host to Reconnecting{attempt, next_in} and dials again with the session's resume token on R6's schedule; buffers stay editable throughout (src/tests/remote_reconnect.rs types in a remote tab while the link is down)"
    required: true
    manual: false
  - id: "C2"
    text: "Reconnect Now dials at once; a waiting sign-in prompt pauses the schedule; Disconnect while Reconnecting stops it and shows Disconnected"
    required: true
    manual: false
  - id: "C3"
    text: "On resume the new connection goes into the window's Conn (waiting reads run once on it), the pill reads Connected, and the window re-stats every open file through DiskSync::check_open_files: a file changed on the host meanwhile reloads when clean and asks Reload or Keep Mine when not"
    required: true
    manual: false
  - id: "C4"
    text: "The grace ending, or the daemon answering with a fresh session, shows Disconnected with Reconnect; Reconnect after that starts a fresh session and re-lists the tree (a file added on the host meanwhile shows)"
    required: true
    manual: false
  - id: "C5"
    text: "A lost link shows one toast, kept in the notification inbox, naming the host and that it's reconnecting; a resume resolves it; strings in chrome.ftl"
    required: true
    manual: false
  - id: "C6"
    text: "A port forward's listener stays across a reconnect and its connections drop (Forwards follow Conn already; checked through the window)"
    required: true
    manual: false
  - id: "C7"
    text: "A reconnect that finds the host's server missing or another build shows Installing, then resumes or starts fresh"
    required: true
    manual: false
---

# A remote window reconnects by itself: Reconnecting with backoff, Disconnected when the grace ends, a connection-lost notification, and a re-check of open files on resume (remote phase 9, D § 7, § 11) (Mac T2335)

# A remote window reconnects by itself: Reconnecting with backoff, Disconnected when the grace ends, a connection-lost notification, and a re-check of open files on resume (remote phase 9, D § 7, § 11)

Split from T1991 (rev 4), part 7: the parent's "Reconnecting pill", "a 'connection lost' notification inbox entry", "version-mismatch re-deploy on reconnect", and D § 7 Detection, Backoff and On resume (re-stat of open buffers) for the window.

Today `RemoteLink`'s `_lost` task calls `disconnected` on a lost link (crates/fe-workbench/src/remote_window.rs ~400); `PillState::Reconnecting { attempt, next_in }` and `PillAction::{ReconnectNow, Reconnect}` exist (crates/fe-workbench/src/remote_pill.rs, with goldens) but nothing drives Reconnecting. A toast goes to the inbox through `toast::show`; no inbox file needs changing. `DiskSync::check_open_files` already stats through `hosts.fs`. Language servers restart on a fresh session in part 15, not here.

Not here: tabs opened while reconnecting (part 11), queued saves (parts 12, 13), terminals (parts 9, 10). Tree rows greyed while reconnecting (D § 11) isn't in T1991's list and isn't carried.

T2064 (ready) also edits remote_window.rs; whichever lands second rebases.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Lead note (helium, 12-11)

fe-workbench `src/tests/mod.rs` is held on helium by two other lanes, one of them parked on the person's decision, so it's out of this card's scope here. `crates/fe-workbench/src/tests/remote_window.rs` is in scope instead. Register `remote_reconnect.rs` as its child (`#[path = "remote_reconnect.rs"] mod remote_reconnect;`), so the tests reuse `super::{Served, Mapped, app, open_window, window_on, choose, draw}` and `super::super::{panel, rows, toasts}` as they are. Add a resumable dialer next to `Served::dial` there: a `tenmoku_server::Daemon` on a ManualClock with a cuttable link. Don't copy helpers.

## Implementation notes

- **Reused, not rewritten:** the schedule is `fe_remote_client::Backoff` (reconnect.rs); resume vs fresh is `Conn::reconnected`'s answer plus the session token kept on the link; the lost toast is a `ToastLayer::push` later `dismiss`ed, as `update_check.rs` does with its "checking" toast; the re-stat is `Workbench::check_open_files` (DiskSync); the tree's re-list is `ProjectPanel::apply_fs_changes(&[FsChange::Rescan])`. `ProjectPanel::start`'s watch-then-list code moved into `follow_root`, which `start` and the new `relist` share. The ssh dialer sends the token through `Connector::connect_resuming` (`Dial::resume`).
- **Tests** (`src/tests/remote_reconnect.rs`, a child of `tests/remote_window.rs`) use `Served`, `Mapped`, `app`, `window_on`, `choose`, `draw` and `tests/mod.rs`'s `panel`, `rows`, `toasts` as they are. `Served::dial_daemon` sits next to `Served::dial`: a `tenmoku_server::Daemon` on a `ManualClock` serving the mapped folder, with cuttable links and a host that can be made unreachable. `session()`'s mux settings and location became `client_mux()` and `location()`, and the mapped files `Served::mapped()`, shared by both dialers.
- **A fresh session while reconnecting** (C4) closes that connection and shows Disconnected; Reconnect then starts a fresh session (resume `None`), the `Conn` sees a new session, and each window's tree relists. C7's "starts fresh" is that path: an install whose daemon never had the session shows Installing, then Disconnected, then Reconnect starts afresh.
- **The sign-in pause:** a prompt holds the dial, so no attempt is scheduled while it waits; the link also pauses `Backoff` from the Needs sign-in step until the next Connecting step. A GPUI test's background work runs on its own thread, so it can't leave a dial waiting on a prompt: the test holds the dial (`stall_dial`) and reports its steps (`dial_reports`, test-only).
- **Review round 1:** the grace has a timer of its own from the drop (F1), so an attempt hung on its handshake, an install or a sign-in prompt is cancelled when the grace ends and the window shows Disconnected; the backoff's timer only dials. A redial records the window it prompts in, so Sign In brings that one forward once the first window has closed (F2).
- **Missed pongs** end the link through `Mux::lost_async` as EOF does (fe-remote-proto's `mux_heartbeat.rs` covers the two missed pongs); the window tests cut the link, their mux having no heartbeat on real time.
- **Test-only `ProjectPanel::stop_polling_repository`:** the tree's 2 s repository poll stats through the host; with the link down that stat waits for the next connection, which in a test runs on the one thread that would bring it back. In the app it waits on a background thread, one poll at a time, and answers on resume.
- **Wording:** the lost toast reads "Lost connection to neon. Reconnecting…" with "Your edits are kept." The design's "saves will finish when it's back" waits for queued saves (parts 12, 13). While an attempt runs the pill's `next_in` is zero.
