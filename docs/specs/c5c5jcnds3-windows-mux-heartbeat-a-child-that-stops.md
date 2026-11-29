---
task_uid: "01m8jxt11jgzayhac5c5jcnds3"
task: "T780"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test and alive() run on unix only, with a comment giving the MSYS exec limit, or use a native Windows child that closes its stdin and keeps its stdout open until it's killed"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test no longer runs this test into its 600 s timeout, on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux still run and pass a_child_that_stops_reading_is_killed_and_reaped"
    required: true
    manual: false
---

# Windows: mux_heartbeat a_child_that_stops_reading_is_killed_and_reaped times out at 600 s (MSYS sh exec keeps stdin open, so the writer never fails) (Mac T2231)

# Windows: mux_heartbeat a_child_that_stops_reading_is_killed_and_reaped times out at 600 s (MSYS sh exec keeps stdin open, so the writer never fails) (Mac T2231)

`fe-remote-proto::mux_heartbeat a_child_that_stops_reading_is_killed_and_reaped` (crates/fe-remote-proto/tests/mux_heartbeat.rs:310) runs on GH CI windows Test until nextest kills it at 600 s (pr15 run, 2026-11-29, run 46221908285). The 600 s is `.config/nextest.toml`'s `slow-timeout` of 60 s with `terminate-after = 10`.

Cause: the test is POSIX by design. Its child is `sh -c 'head -c N >/dev/null; cat welcome; exec sleep 600 <&-'`, and it counts on `exec` replacing the shell. Only then does `<&-` close the last handle on the child's stdin, so that the mux's writes fail (`Lost::Io`), and only then is the pid that `Link` kills (crates/fe-remote-proto/src/link.rs) the process holding stdout. Git for Windows' MSYS `sh` can't exec in place. It starts `sleep` as a new Windows process, and the `sh` process stays behind holding the pipe ends it inherited. So stdin never closes, the loop never sees `client.lost()`, and a kill of `sh` would leave `sleep` holding stdout. `alive` runs MSYS `kill -0` with `Child::id()`, a Windows pid rather than an MSYS one, so it couldn't check the reap there either.

Fix (test only, crates/fe-remote-proto/tests/mux_heartbeat.rs): mark the test and its `alive` helper `#[cfg(unix)]`, with a comment giving the MSYS exec limit: no exec in place, so the shell keeps its stdin and the killed pid isn't the one holding stdout. Also gate what only this test uses, or move it into the test: `read_of` and the imports `Hello`, `Welcome`, `SessionToken`, `PROTOCOL` and `encode`. Otherwise Windows Clippy (`-D warnings`) goes red on unused imports and dead code. The alternative C1 allows is a native Windows child for this test (not `sh`) that takes the Hello, writes the Welcome, closes its stdin and keeps its stdout open until it's killed. That needs no MSYS, and the reap check then needs a Windows-side `alive`. Either way the other tests in the file still run on Windows.

## Tests

- GH CI windows Test no longer runs this test into its 600 s timeout, on a ci/T<n>-windows draft PR (manual). The Windows Clippy job stays clean for this file.
- `a_child_that_stops_reading_is_killed_and_reaped` still runs and passes on the gate (Linux) and on macOS. Criteria-file name: `a_child_that_stops_reading_is_killed_and_reaped` (bare, unique).

## Helium reconstruction (lead, 11-29)

The visible words are the Mac's. Helium completed the end of the title after "keeps st…", C1's tail ("…that closes its stdin and keeps its stdout open until it's killed"), the run date, the rest of the Cause after "…; exec sleep 600 <&-' and", the rest of the Fix after "`#[cfg(unix)]`,", and the Tests section. Checked at helium main 80ceac79c: the script relies on exec replacing sh, and the 600 s matches nextest's terminate-after. That MSYS keeps the handles is the brief's cause, read through the title. Helium can't run it on Windows. **Helium addition:** after `#[cfg(unix)]`, `read_of` and five imports are unused on Windows (each is used only at mux_heartbeat.rs:300-371), which Windows Clippy would reject.

## Implementation notes

- `a_child_that_stops_reading_is_killed_and_reaped` and `alive` are `#[cfg(unix)]`, with the MSYS exec limit in a comment. The five imports only that test uses moved into it, and `read_of` (one call) became a local `FsOp` there, so Windows has no unused items. No new helper or component.
- Checked on helium: all 15 `mux_heartbeat` tests pass on Linux; `cargo clippy -p fe-remote-proto --test mux_heartbeat -- -D warnings` is clean for `--target x86_64-pc-windows-msvc` and `aarch64-apple-darwin` (check only: nothing links or runs there).
- GH CI on draft PR #18 (`ci/t2231-windows` 431b7ec1b, run 46286013255): the macOS job (141418701281) logs `PASS [ 0.039s] fe-remote-proto::mux_heartbeat a_child_that_stops_reading_is_killed_and_reaped`, and the Linux job (141418701284) passes it too. The Windows job (141418701365) doesn't run it and has no timeout. All three ran the same copy of `mux_heartbeat.rs` and passed Clippy; each job's Test step is red only on failures outside that file.
