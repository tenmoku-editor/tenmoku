---
task_uid: "01m8n1yj7tc52tg2fbcjafq589"
task: "T489"
rev: 1
type: "refactor"
complexity: "xs"
criteria:
  - id: "C1"
    text: "KillDaemon is defined once, in crates/tenmoku-server/tests/common/mod.rs, and daemon_attach.rs and pty_service.rs both use it"
    required: true
    manual: false
  - id: "C2"
    text: "fe-remote-client's remote_fs.rs, remote_pty.rs and port_forward.rs build their served link through one constructor in tests/common/mod.rs; none keeps its own copy"
    required: true
    manual: false
  - id: "C3"
    text: "the tenmoku-server and fe-remote-client test suites pass unchanged in count (no test removed or renamed), on macOS and Linux"
    required: true
    manual: false
---

# Test helpers from T2063 review F4: one KillDaemon in tenmoku-server tests/common and one Served constructor in fe-remote-client tests/common (Mac T2240)

Review follow-up to T2063 (codex r1 F4, low): duplicated test helpers, listed under "Reuse" in
docs/decisions/21wxgvhv0z-remote-pty.md. Test-only, no behaviour change.

- `KillDaemon` is defined twice in tenmoku-server's tests: `crates/tenmoku-server/tests/daemon_attach.rs:22`
  and `crates/tenmoku-server/tests/pty_service.rs:377`. Move one copy into
  `crates/tenmoku-server/tests/common/mod.rs` and have both files use it.
- `crates/fe-remote-client/tests/remote_pty.rs:48` `served()` repeats `remote_fs.rs:44`'s `Served::wrapped`
  set-up (and `port_forward.rs:65` has its own `served()`). Move the shared constructor into
  `crates/fe-remote-client/tests/common/mod.rs` and have remote_fs.rs, remote_pty.rs and port_forward.rs use it.
- Out of scope: the `fifo` helper, which is in both crates and can't be shared without a test-support crate,
  and the server's copy of about 25 lines of fe-terminal's `LocalPty::open`, which would need tenmoku-server to
  depend on fe-terminal (alacritty_terminal). Leave both as the decision file records.
