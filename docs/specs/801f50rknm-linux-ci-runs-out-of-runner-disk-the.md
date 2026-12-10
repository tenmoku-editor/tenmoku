---
task_uid: "01m9777xenarytst801f50rknm"
task: "T2383"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "GH CI linux job passes on a draft PR from a ci/* branch (cite its run id): Clippy, Test, Remote development over a real sshd, Kiln builds and tests on its own, and The app launches and draws a frame all green"
    required: true
    manual: false
  - id: "C2"
    text: "That run's linux log prints df -h / after the Test build and before the tenmoku-server build, with at least 15G available at each point"
    required: true
    manual: false
  - id: "C3"
    text: "The real_sshd tests still run (not skipped) in that run: its nextest summary for them shows 3 tests run"
    required: true
    manual: false
---

# Linux CI runs out of runner disk: the workspace test build fills target/debug/deps (110G of 115G free), and the real-sshd step builds tenmoku-server before any space is freed

## Why

GitHub CI's linux job on main has failed on its last runs because the runner's disk fills:

- Job 146000496249 (run 47623773770), Test step, ~13 min into compiling: `couldn't create a temp dir: No space left on device (os error 28)` under target/debug/deps, then `ld terminated with signal 7 [Bus error]`. Job 145857592676 (run 47578591757) the same. Jobs 146272084312 and 146062425929 died 17 and 22 min in with no log (BlobNotFound), consistent with the same overflow.
- After "Free runner disk" the runner has ~115G free; the last green linux job (145747409305) built `110G target/debug/deps`. Tests grew from 13360 to 13641 since, so the margin is gone. `[profile.dev]` already uses `debug = "line-tables-only"`.
- Draft PR job 146336857649 got through Test, then "Remote development over a real sshd" (scripts/ci-sshd.sh) ran `cargo build -p tenmoku-server` before "Free the workspace's test binaries" and failed: `failed to build archive ... librustix-....rlib: No space left on device`.

## What to do

- Move "Remote development over a real sshd" after "Free the workspace's test binaries" (its nextest relinks only real_sshd).
- Make the Test build smaller on the linux job, e.g. `CARGO_PROFILE_DEV_DEBUG=0` in that job's env.
- Free more of the runner in "Free runner disk" (e.g. /opt/hostedtoolcache, /usr/lib/jvm, /opt/microsoft, /opt/google, /usr/local/share/chromium, /opt/az).
- Print `df -h /` after the Test build and before the tenmoku-server build.

Evidence needs a GH run: commit, then block for the lead to push a ci/* branch and open a draft PR (workers don't push). Not part of this card: windows Clippy (T2357) and the language_icons screenshot goldens (T2372).

## Implementation notes

- Linux job only: `CARGO_PROFILE_DEV_DEBUG=0`, more preinstalled directories removed (all of
  `/opt/hostedtoolcache`), the real-sshd step moved after "Free the workspace's test binaries"
  with `--test real_sshd` so nothing else in fe-remote-client is relinked, and `df -h /` after
  Test and before the server build. `scripts/ci-sshd.sh` needed no change.
- Reused the existing free-disk steps and the status-keeping `df` pattern of the kiln step.
- `kiln/crates/kiln-platform/tests/crash_report.rs` (added to scope after run 48208222891): the
  expected panic location comes from `file!()`, since kiln on its own has `crates/…`, not
  `kiln/crates/…`. Passes in the repo and in a prepared stand-alone copy (macOS).
