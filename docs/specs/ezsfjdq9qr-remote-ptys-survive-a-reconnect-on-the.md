---
task_uid: "01m9fw5rpkqmmf5tezsfjdq9qr"
task: "T902"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A pty's channel thread keeps its socketpair across a lost link and continues on the next connection of the same session from its recv_next: the terminal's socket gets every byte the program wrote once and in order, with the link cut inside a frame (tests/remote_pty_resume.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "Keystrokes written while the link is down are held (up to a window) and reach the shell once on resume"
    required: true
    manual: false
  - id: "C3"
    text: "PtyControl gains a link notice with a default method (Reconnecting, Resumed, Gap{lost}, Ended), so fe-terminal/tests/pty_host.rs's fake needn't change; a Gap or a fresh session is told through it, and a fresh session ends the pty as a lost link does today"
    required: true
    manual: false
  - id: "C4"
    text: "remote/pty.rs's module doc no longer says a lost link ends the pty"
    required: true
    manual: false
---

# Remote ptys survive a reconnect on the client: the pty channel resumes on the next connection, and link state and gaps reach the terminal through PtyControl (remote phase 9, D § 7) (Mac T2337)

# Remote ptys survive a reconnect on the client: the pty channel resumes on the next connection, and link state and gaps reach the terminal through PtyControl (remote phase 9, D § 7)

Split from T1991 (rev 4), part 9: the client half of the parent's "re-attaches with scrollback replay" for terminals and tasks (tasks run in terminal tabs, so they're ptys too). The terminal's UI is part 10.

`PtyStream { io, exited, control }` is built in remote/pty.rs (~99), crates/fe-remote-client/tests/remote_pty.rs and crates/fe-terminal/tests/pty_host.rs; a default trait method keeps the last two unchanged. Precedent: T2063 (990b5d251) and `docs/decisions/21wxgvhv0z-remote-pty.md`.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- **Who lists the ptys.** `Hello.resume` must name each pty channel, or the server hangs it up (T901). `RemoteHost::resume_streams` returns that list, and the window's redial sends it (`RemoteLink::redial`, fe-workbench/src/remote_window.rs). `pty_resume_tests` there drives the real lost-link, backoff and redial path with a pty open. It has its own small dialer onto an in-process daemon: `Served::dial_daemon` (fe-workbench/src/tests/remote_window.rs) is private to `tests` and that file is outside this card's scope.
- **Listing a new pty (review round 1, F1).** A pty is listed only while its open's link is still up, checked under the list's lock. A link lost between the shell's start and the listing fails the open with `LinkError::Lost`, and the host hangs the unlisted shell up at the resume. `before_next_pty_is_listed` (test-support) forces that boundary.
- **Notices.** `PtyControl::watch_link` takes a closure, called by the pty's writer thread between its writes to `PtyStream::io`. So a `Gap` falls exactly between the bytes before and after it, for a closure that waits for the terminal to read `io` dry. A notice with no watcher is dropped.
- **Redraw.** On a `Gap` the channel's thread sends the terminal's size again itself (D § 7); part 10 only resets the emulator and prints its line.
- **Held input.** Up to `INITIAL_WINDOW` unacknowledged bytes; past that the terminal's writes to `io` wait.
- **Let go while down.** A pty killed, or whose shell's exit is read, while the link is down keeps its thread until the next connection, resumes there and drops, so the host is told.
- **Registry.** The resume handles are kept in a process-wide list keyed by session token, not in `RemoteHost`: the window builds a new `RemoteHost` on each reconnect.
- **Reused.** `Conn::next` / `next_unless` (remote/conn.rs), `Wakeup` (remote/mod.rs), fe-remote-proto's `ResumableStream` and `testing::cut`, tests/common's `Host`. `tests/remote_pty_resume.rs` has its own small `Pty` and `fifo` helpers; they match `tests/remote_pty.rs`'s in part and `tenmoku-server/tests/pty_resume.rs`'s `fifo`/`seq`, and could move to tests/common in a follow-up (out of scope here).
