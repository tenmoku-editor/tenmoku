---
task_uid: "01m9qwvffc64c354w16yfwk3kz"
task: "T2499"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "After a reconnect within the grace, a remote process's stdio resumes through RemoteHost on the next connection (the same resume path as ptys), every byte once, in order"
    required: true
    manual: false
  - id: "C2"
    text: "Past 8 MiB the owner is told through fe-host's ProcessHost stream (a link notice like the pty's); the process is ended only where its rule says (a language server: part 15)"
    required: true
    manual: false
  - id: "C3"
    text: "A run's output shows 'N bytes of output were lost while disconnected' at the gap and carries on; runs and tasks are ended if the grace expires (D § 11)"
    required: true
    manual: false
---

# A remote window resumes its processes' stdio after a reconnect: the owner gets a link notice, and a run shows how many bytes were lost at the gap (remote phase 9, D § 3, § 7)

# A remote window resumes its processes' stdio after a reconnect: the owner gets a link notice, and a run shows how many bytes were lost at the gap (remote phase 9, D § 3, § 7)

**Client half** of the remote process resume, split from T2342 (the server half) like the pty resume's T2333/T2337. It needs T2342 on main. It also follows Mac T2337 (lent to helium; `Hello.resume` from `RemoteHost::resume_streams()`, `PtyControl` link state), which arrives with helium-batch-292: reuse that resume path for processes rather than writing a second one.

Split from T1991 (rev 4), part 14: the parent's "server keeps ... tasks/LSP alive for a grace period", for processes. D § 3 Grace period ("Language servers and debug adapters keep running, with up to 8 MiB each"), D § 7 Overflow (*Run or task output*).


## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- **One registry.** T2337's `KEPT`/`Listed` and `RemoteHost::resume_streams` moved from `remote/pty.rs` to `remote/mod.rs`; a program's main and stderr channels are listed there with the ptys', so the window's redial (`remote_window.rs`, unchanged) asks for both. The wait for a new channel's first event is shared too (`first_event`).
- **No thread per pipe.** Each channel takes itself up from a `Conn::watch` watcher, so it resumes whether or not anyone is reading. A thread is spawned only for a channel or a program let go while the link is down (to deliver held input and the release).
- **Link notice.** `ProcessIo::stdout_link`/`stderr_link` register a `LinkWatch` (the pty's `LinkNotice`), called from inside the reader's `read`, so a `Gap` falls exactly between the bytes before and after it. With no watch registered, a gap fails the read and every later one, so formatters and filters never take output with a hole for whole.
- **Exit, signals, release.** `Exited` is asked again on each new connection; `wait`/`kill`/`cancel_within` are sent again if their link goes; a signal while the link is down is not held (returns false). A release while down is sent once resumed.
- **Run output.** `run_process.rs`'s `UpToGap` ends a line cut by a gap there, then adds `workbench-runs-output-lost`. The line goes to the run's sink like any other.
- **Stdout dropped while stdin is held.** `ResumableStream::cancel` (new, `mux/stream.rs`) asks the host to close the program's stdout, on this link or the next; `ChildOut`'s drop calls it. The server already honoured the cancel.
- **Test changes.** `tests/remote_process.rs`: the lost-link test disconnects (a read now waits for the next link), and the two frame-order tests allow for resumable chunk framing and the earlier acknowledgement frames.
- **Reused.** `Conn::watch`/`next`/`next_unless`, `Wakeup`, `ResumableStream`, `fe_host::LinkNotice`/`LinkWatch`, tests/common's `Host`.
- **Shared fixtures.** `tests/common/resume.rs` holds the resume tests' `Server`, `Client`, `fifo` and `seq`, used by `remote_pty_resume.rs` and `remote_process_resume.rs`.
- **Copies.** `run_process.rs`'s `link_tests` connect/reconnect and `fifo` helpers repeat `remote_window.rs`'s `pty_resume_tests` and `tests/common/resume.rs`; fe-workbench can't use another crate's test support.

### After review round 1

- A lost reap answer (F1): the host forgets a program as it reaps it, so
  `RemoteExit` hears how it ended (`Exited`, which reaps nothing) before it
  sends `Wait`, `Kill` or `Cancel`; a kill or cancel signals the group first.
  No server or wire change.
- Input for a channel no connection will have again fails (F2), and a gap
  right after a part cut at `MAX_LINE` ends that line first (F4).
