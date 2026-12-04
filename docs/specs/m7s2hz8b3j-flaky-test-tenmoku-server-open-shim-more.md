---
task_uid: "01m8x48dx58r00mam7s2hz8b3j"
task: "T514"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "sh() reads the Open reply to End(Ok) before claiming the stream, with a comment"
    required: true
    manual: false
  - id: "C2"
    text: "200 consecutive runs of the open_shim binary pass under load on a Linux host"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p tenmoku-server --test open_shim passes"
    required: true
    manual: false
---

# Flaky test: tenmoku-server open_shim more_files_than_one_request_opens_is_an_error_not_a_request: sh() drops the Open reply before its End, and the cancel hangs the shell up before Exited

Flaky test: `tenmoku-server::open_shim more_files_than_one_request_opens_is_an_error_not_a_request` (crates/tenmoku-server/tests/open_shim.rs) failed in GitHub CI Linux run 47013310210 (main after T1714). It panicked at open_shim.rs:97:22 with `Some(End(Ok)) before the exit` after 0.011 s. It passed in runs 47020059733 and 46961593885. The server's log shows the session alive until after the panic ("lost its link: the peer closed the link" follows it), so the link wasn't lost.

Cause (test-only): the file's `sh()` helper reads the `Open{Pty}` reply's `Data` (`Opened`), claims the stream and returns. That drops `reply` without waiting for the reply's `End`. A dropped `Call` whose `End` hasn't been routed yet sends a `Cancel` (fe-remote-proto mux/stream.rs `Drop for Stream`, `cancel_call`). On the server, `pty::serve` (crates/tenmoku-server/src/pty.rs:111-118) sends `Opened`, ends the reply, and then checks `incoming.stream.cancelled()` while it still holds `incoming`. If the client's `Cancel` lands in that window, which a descheduled pty thread on a loaded runner widens, the server hangs the shell up on purpose and returns. Its comment explains why: a cancel may have purged `Opened` unsent. The pty `Stream` is then dropped, and dropping a stream ends its direction with `End(Ok)`. The client then sees `Started`, then `End(Ok)` with no `PtyOut::Exited`, which is exactly the failure. Every other way for the pump to end without `Exited` needs the client to end or cancel the pty stream, or a poller error, and none of those happened here.

The production client does not do this. `fe-remote-client` remote/pty.rs `started()` reads the reply through to its `End` before it claims the stream. `tests/pty_service.rs` `open()` asserts the `End(Ok)` (line 93). `src/pty_tests.rs` keeps its `reply` alive. So the server behaves as designed and no user-visible bug follows. Every test in open_shim.rs that uses `sh()` is exposed. This one is just the fastest to exit.

Fix (test-only, open_shim.rs): in `sh()`, after decoding `Opened`, read the reply to its end, as pty_service.rs does: `assert_eq!(reply.recv(), Some(Event::End(Status::Ok)))` (or a match with a clear panic). Do this before claiming the stream, with a one-line comment that dropping the request before its `End` cancels it, which hangs the shell up. Change nothing in src/.

Overlap: T2351 (ready, refactor) plans to merge this fixture with pty_service.rs's `open()`, which already waits for the `End`. If T2351 lands first and its shared fixture covers open_shim.rs, this card is done. Otherwise T2351 rebases onto this one-line change.

No regression test (test-only fix). Prove it with repeated runs: 200 consecutive runs of `cargo nextest run -p tenmoku-server --test open_shim` pass on a Linux host while another full tenmoku-server test run loads it. To confirm the cause, temporarily put a `thread::sleep(50 ms)` between pty.rs's `end(Status::Ok)` and its `cancelled()` check. The old `sh()` then fails with `End(Ok) before the exit` every time and the fixed one passes. Don't commit the sleep.
