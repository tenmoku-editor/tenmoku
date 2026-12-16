---
task_uid: "01m9y2as0bm9xkztv53vs7hrpq"
task: "T2519"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "In main's post-merge check for T2506 (run 01m9xwh5587yab6a0zzrxedmw7, 12-15, load ~50) fetch_from's hard 10 s real-time deadline at crates/fe-git/tests/remote.rs:416 expired on the ssh fetch to a port nothing should listen on (the test took 25 s; the other fe-git::remote tests took 28-35 s, about 10x their usual time). Two test-side causes: spawning git plus ssh -o BatchMode=yes is slow under load, and the port is bound, dropped and reused at :359-361, so another process can bind it in between and ssh then waits for a banner that never comes. The test no longer fails because a loaded machine is slow: use a deadline load can't reach (e.g. 60 s, as other tests use), keeping the clear message when git truly never finishes. If the reuse window is cheap to close, close it too (e.g. keep the port reserved without listening). Test-only: no change to crates/fe-git/src."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: publish_and_errors passes 20 times under load (cargo nextest run -p fe-git --test remote -E 'test(publish_and_errors)' --stress-count 20 beside a parallel build); the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: fe-git remote::publish_and_errors panics 'fetch from ssh://git@127.0.0.1:<port>/x.git still running after 10 s' under load

## Implementation notes

- `fetch_from`'s deadline is 60 s; the separate 10 s `elapsed` assert is gone.
- The reuse window is closed with `std` alone: a listener that keeps its port
  and hangs up on every connection, in place of the bound-then-dropped port.
  The new `serve` helper in `tests/remote.rs` also runs the existing 401 server.
- Proof: `cargo nextest run -p fe-git --test remote -E 'test(publish_and_errors)' --stress-count 20`
  beside a clean `cargo build --workspace --all-targets` with its own build
  directory: 20/20 passed in 32.5 s, load average about 38 on 14 cores, the
  build still running at the end.
