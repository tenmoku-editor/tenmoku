---
task_uid: "01m9g44fw8k24znz1sfqzrqex7"
task: "T2472"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "Every wall-clock assertion in crates/fe-emmet/tests/hostile.rs checks scaling or a load-proof budget that quadratic work on its input would still exceed"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-emmet passes 20 times in a row while a workspace build runs"
    required: true
    manual: false
---

# fe-emmet hostile timing tests flake under load: extracting_from_a_hostile_row_is_quick failed main's post-merge check at 0.526 s against a 500 ms budget

## Problem

`fe-emmet::hostile extracting_from_a_hostile_row_is_quick` failed main's post-merge check on 41257450f (run 01m9g1gspsj357qtsj49zqq7wp, 0.526 s under a 14424-test workspace run). It passes alone (all four rows in about 0.5 s total, debug build). The test asserts a wall-clock budget of 500 ms per 1 MiB row; the other hostile tests in `crates/fe-emmet/tests/hostile.rs` (lines ~13, ~91, ~110) assert 50 ms budgets and can fail the same way under load.

The intent of these tests is to catch super-linear (quadratic) work on hostile input, not to bound absolute speed on a loaded machine.

## Change

Make the timing assertions in `crates/fe-emmet/tests/hostile.rs` robust under load while still failing for quadratic behaviour. Either:
- compare the time for input size n with the time for 4n (or 8n) and assert the ratio stays well under quadratic (e.g. < 16 for 4n), taking the best of a few repetitions; or
- raise the absolute budgets far enough that load cannot reach them but quadratic work on the given sizes still would (show the arithmetic in a comment).

Prefer one small helper inside the test file used by every timing test in it. Test-only change; no production code changes.

## Implementation notes

- One helper in `crates/fe-emmet/tests/hostile.rs`, `quickly`: a 10 s budget,
  and it refuses inputs under 512 KiB, where quadratic work (2.7e11 steps)
  takes over 4 minutes at 1 ns a step. No existing shared timing helper.
- The `(`, `div>`, `$` and `li*` sibling inputs grew past that size.
- Inputs of a few bytes are no longer timed: quadratic work on them can't
  reach any load-proof budget. Their error results are still asserted, and
  nextest's `slow-timeout` stops a hang.
- C2: 20 consecutive `cargo nextest run -p fe-emmet` passes (45 tests each)
  beside `cargo build --workspace --all-targets` in a separate target
  directory, load average 44 to 112.
