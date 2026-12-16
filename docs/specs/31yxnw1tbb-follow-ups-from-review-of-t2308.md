---
task_uid: "01m9ztptd4vx639r31yxnw1tbb"
task: "T2527"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T2308

Findings of the review of T2308 that don't block the merge (below merge.block_severity):

- F1 low crates/fe-remote-proto/tests/mux_accept_cap.rs:14: The new raw_server fixtures duplicate crates/fe-remote-proto/tests/mux_credits.rs:237, and both new files independently implement the identical lost_over helper. These perform the same jobs and violate the repository's explicit test-helper reuse rule; Implementation notes do not identify these copies.
  fix: Factor the handshake fixture into fe-remote-proto's testing module with configurable client Config and peer window, and share the protocol-loss assertion. If the shared-home change is outside scope because of T2248, record all copies and the proposed extraction in Implementation notes as AGENTS.md permits.
  instances: crates/fe-remote-proto/tests/mux_accept_cap.rs:14, crates/fe-remote-proto/tests/mux_unclaimed_cap.rs:16, crates/fe-remote-proto/tests/mux_accept_cap.rs:38, crates/fe-remote-proto/tests/mux_unclaimed_cap.rs:31

- F2 low crates/fe-remote-client/tests/stderr_line_cap.rs:19: Largest duplicates the process-wide allocation tracker in kiln/crates/kiln-plugin/tests/process_stream.rs:31. Implementation notes already identify this duplication and propose an out-of-scope shared home, so this is documented follow-up work rather than an additional merge blocker.
  fix: Have the lead track extraction of a reusable allocation tracker into shared test support; each test binary can retain its own #[global_allocator] declaration.
  instances: crates/fe-remote-client/tests/stderr_line_cap.rs:19


## Lead note (12-16)

F1 only. Resized m -> s and narrowed to fe-remote-proto: move the raw_server handshake fixture (configurable client Config and peer window) and the shared lost_over assertion into crates/fe-remote-proto/src/testing/ (a new raw_server.rs there plus its mod.rs line), and have mux_credits.rs, mux_accept_cap.rs and mux_unclaimed_cap.rs use it. No behaviour change; the three test files pass unchanged in what they assert.
F2 is closed by lead disposition, not fixed: the other copy is in kiln-plugin's tests, a separate workspace that fe-* test binaries can't share test support with, and each binary needs its own #[global_allocator] anyway. Don't touch crates/fe-remote-client.

## Implementation notes

- F1: `raw_server` (client `Config` and peer window) and `lost_over` now live
  in `crates/fe-remote-proto/src/testing/raw_server.rs`, on the existing
  `RawPeer` and `testing::location`. The three named test files use them.
- Still a copy: `crates/fe-remote-proto/tests/stream_resume.rs:351`
  (`raw_server`), outside this task's scope. It can become
  `testing::raw_server(quiet(), INITIAL_WINDOW)`.
- F2: closed by lead disposition, not changed.
