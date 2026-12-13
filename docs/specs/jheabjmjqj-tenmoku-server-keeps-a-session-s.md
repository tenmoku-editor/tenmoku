---
task_uid: "01m8vh432rqg3xcejheabjmjqj"
task: "T2342"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A session's processes keep running through the grace; each stdio stream keeps up to 8 MiB unacknowledged, and a re-attaching client resumes it from its recv_next, cut inside a frame in each direction: every byte once, in order (tests/process_resume.rs at the protocol level)"
    required: true
    manual: false
  - id: "C2"
    text: "Past 8 MiB unacknowledged the resumed stream starts with a Gap carrying how many bytes were lost, and the process keeps running"
    required: true
    manual: false
  - id: "C3"
    text: "When the grace expires the session's processes are ended; a fresh session (no parked state) gets no resume and no Gap"
    required: true
    manual: false
---

# tenmoku-server keeps a session's processes through the grace with 8 MiB per stdio stream and resumes them on re-attach, with a Gap past the cap (remote phase 9, D § 3, § 7)

# tenmoku-server keeps a session's processes through the grace with 8 MiB per stdio stream and resumes them on re-attach, with a Gap past the cap (remote phase 9, D § 3, § 7)

**Server half** of the remote process resume, split like the pty resume: server T2333 (landed b40f2113c), client T2337. The client half (resuming stdio in RemoteHost, the owner's link notice, the run's gap line) is its own card and depends on this one.

Precedent: T2333's `git show --stat b40f2113c`. It touched the service, server.rs, lib.rs, testing.rs, the proto type, a 3-line client literal, and the existing service tests. The scope below mirrors that for the process service (T2062's `process/` module).

Test at the protocol level in `crates/tenmoku-server/tests/process_resume.rs`, as `pty_resume.rs` does: a test client drops the link, re-attaches with its recv_next, and checks the bytes.

Split from T1991 (rev 4), part 14: the parent's "server keeps ... tasks/LSP alive for a grace period", for processes. D § 3 Grace period ("Language servers and debug adapters keep running, with up to 8 MiB each"), D § 7 Overflow (*Run or task output*).


## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- `ProcOpen::resumable` (fe-remote-proto `process.rs`) makes a program's channel and its stderr channel `ResumableStream`s on both ends, as `PtyOpen::resumable` does for a pty (T2333). The client's literal says `false` until T2337 resumes them.
- Server: `process/pipes.rs` splices a pipe to a `Channel` (plain `Stream` or `ResumableStream`, the same split as `pty.rs`'s `Channel`). The session keeps each resumable channel's `ResumeHandle` and `Splice` (`process::Kept`, `Session::process_channels`); `Shared::accept` answers them in `Welcome.streams` beside the ptys, through the same loop (`TakenBy`), and `serve_link` resumes them before any request, then pokes the splice so a send the standing answer refused (`MuxError::Overflow`) goes again. A channel the resume doesn't list is let go (stdout closes as at a cancel, stdin as at its `End`); the program runs on, the client's to reap or release on channel 5. The grace's end lets every kept channel go, and the programs are ended as before (TERM, then KILL).
- The cap is `process::PROCESS_KEPT`, 8 MiB per stream (D § 3, § 7). Past it the mux drops the oldest output and answers with `Gap{lost}`; the program keeps running and its output keeps being read.
- A resumable stream's cancel wakes nothing on the server, so the output thread's wait on its pipe looks for it every 100 ms (`CANCEL_LOOK`), as a resumable pty's loop looks.
- Kept channels are forgotten at the next resume that doesn't list them, or at the session's end, not when their program exits: the `End` of a stream the link lost may still need to go again on the next link.
- Reused: `Channels::claim_resumable`, `pty::Owner`, the mux's `ResumeHandle::answer`/`Mux::resume`, and tests/common's `claim_daemon`, `run_daemon`, `serve_client`, `wait_within`.
- Copies (shared home `crates/tenmoku-server/tests/common/mod.rs` is outside this card's scope): `tests/process_resume.rs`'s `cut_client`, `wait_detached`, `alive`, `wait_gone` and `seq` repeat `tests/pty_resume.rs:199` (`cut_client`), `:215` (`wait_detached`), `:245` (`alive`), `:250` (`wait_gone`) and `:280` (`seq`); `resume` is the same shape as `pty_resume.rs:227` over plain `ResumableStream`s. A follow-up could move these into tests/common.
