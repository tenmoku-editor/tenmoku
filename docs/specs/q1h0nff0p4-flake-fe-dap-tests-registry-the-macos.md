---
task_uid: "01m9wjj0haxc3pr1q1h0nff0p4"
task: "T2507"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Under gate load (load average ~38, stack 315 on 12-15) LoginPath's capture of the stand-in login shell timed out on all 5 tries at crates/fe-dap/src/tests/registry.rs:85 (15 s each test); alone they pass in \u003c1 s. The test helper no longer depends on a wall-clock login-shell capture finishing (e.g. build the LoginPath from a known PATH, or wait on the capture without a deadline that load can exhaust), without changing LoginPath itself (T2469 reworks it)."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: the two tests pass 20 times under load (cargo nextest run -p fe-dap with --stress or a loop while a parallel build runs); the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: fe-dap tests::registry the_macos_xcrun_lookup_is_data and the_rust_default_is_lldb_dap_when_found_else_codelldb panic 'the stand-in login shell never gave its PATH' under load

## Implementation notes

The fixture's `login_with` retries the stand-in login shell until a 60 s deadline instead of 5 tries, and the stand-in script `eval`s the command in one shell instead of spawning a second. LoginPath itself is untouched (T2469).
Proof: with 12 busy-loop processes running (load average ~28-38), `cargo nextest run -p fe-dap registry --stress-count 20`: 20/20 iterations passed, 11 tests each.
