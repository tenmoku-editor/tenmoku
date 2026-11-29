---
task_uid: "01m8jb3324m3hnch9jh15d5h37"
task: "T2223"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "With no sccache server running, a cargo build through scripts/ci-env.sh under REGATTA_PIPELINE_UNIT=x/y/z starts a server whose environment (ps -E -p \u003cpid\u003e) has no REGATTA_PIPELINE_ variable"
    required: true
    manual: false
  - id: "C2"
    text: "Two concurrent builds with no server running both succeed and leave exactly one sccache server"
    required: true
    manual: false
  - id: "C3"
    text: "shellcheck scripts/sccache-wrap.sh scripts/ci-env.sh is clean"
    required: true
    manual: false
---

# Start the shared sccache server without Regatta's pipeline marks, so the gate that starts it never pins a host pipeline slot on macOS

## Problem

On macOS a gate's first cargo call starts the shared sccache server as a daemon (ppid 1, own process
group). It inherits the stage's Regatta marks (REGATTA_PIPELINE_UNIT, REGATTA_PIPELINE_RUNNER), and
scripts/ci-env.sh sets SCCACHE_IDLE_TIMEOUT=0, so it never exits. Regatta's StopRun counts every live
marked process as left over (internal/pipeline/stages.go:206), and on macOS it cannot signal one
(procs_darwin.go killMarked returns errNoHandle). So the run that started the server never releases
its host pipeline slot, and a lapsed one is never reclaimed: from 11-26 17:17Z to 11-29 00:25Z the
Mac ran one gate at a time instead of two (run 01m8cdsaa7a89tseke1xg9r2f4, sccache pid 63606). The
lead freed it by restarting the server from a plain shell.

## Fix

Make sure the sccache server a gate or lane starts never carries Regatta's marks: in
scripts/sccache-wrap.sh (or ci-env.sh), when no server is listening, start it with
`env -u REGATTA_PIPELINE_UNIT -u REGATTA_PIPELINE_RUNNER -u REGATTA_PIPELINE_WATCHDOG sccache --start-server`
(keeping the SCCACHE_* settings ci-env.sh exports), racing safely when two compiles start at once.
Keep SCCACHE_IDLE_TIMEOUT=0 and SCCACHE_IGNORE_SERVER_IO_ERROR=1. Only the server loses the marks: the
client and cargo keep them.

## Implementation notes

- The pre-start is in `scripts/sccache-wrap.sh`, not `ci-env.sh`: cargo's first call through the
  wrapper (`rustc -vV`) reaches it before the client could start a server, and it also covers a
  server stopped in the middle of a gate. `ci-env.sh` is unchanged; its `SCCACHE_*` exports reach
  the server as before.
- It acts only when a `REGATTA_PIPELINE_*` variable is set, and unsets all of them for the server
  (so `_CONTAINED` too, not only the three named). Without marks the client starts it as before.
- "Listening" is a bash `/dev/tcp` connect to `SCCACHE_SERVER_PORT` (default 4226), so a compile
  with a server up starts no extra program.
- Review F1: under marks the wrapper unsets `SCCACHE_SERVER_UDS`, for server and client alike, so
  both use TCP. sccache 0.18.0 removes the socket file before binding, so a second start would take
  over a live server's socket.
- Under marks, if nothing listens after the pre-start (it failed, or outran sccache's startup
  timeout), the wrapper runs the compiler directly, so the client never starts a marked server.
- A server that is already running with marks keeps them until `sccache --stop-server`.
- Reused: the wrapper itself and `ci-env.sh`'s settings; no new helper.
- No test file is committed (outside the scope). Checked by hand on macOS with a private
  `SCCACHE_SERVER_PORT` and `SCCACHE_DIR`, two small scratch crates built through
  `ci-env.sh cargo build` with marks set:
  - HEAD's scripts left 4 `REGATTA_PIPELINE_` variables in the server's `ps -E` environment; the
    new wrapper left 0.
  - 20 rounds of two concurrent builds from no server, and 10 more with `SCCACHE_SERVER_UDS` set:
    every build passed, one sccache process (no marks) remained, and no socket file was made.
  - With a fake `sccache` that never listens, the compiler ran directly (its exit status and the
    marks kept) and the client was not called; without marks the client was called as before.
  - A source piped to `rustc -` through the wrapper with no server still compiled.
