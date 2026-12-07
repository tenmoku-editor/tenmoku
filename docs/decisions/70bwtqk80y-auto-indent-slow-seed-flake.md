# T845: the slow-seed auto-indent test's setup parse overran its 5 s cap

## Cause

The test parsed its 8000-item malformed file with `ParseJob::run()`, which
gives up after `FULL_PARSE_CAP` (5 s). On a loaded machine the parse took
longer, `finish` stored no tree, and the precondition
`syntax.tree().is_some() && !syntax.needs_parse()` failed. The failing gate
(run 01m96ksrg5g3ny54p0mzfx3k2c, load 49.83) shows that assertion after 5.7 s,
as do earlier gate logs. The three reruns, alone, took about 2.5 s and passed.

## Fix

Test code only. A `parsed` helper in `auto_indent_host_tests.rs` parses with
`ParseJob::parse(|| false)`, which has no cap. The three tests that built
their setup tree with `run()` use it. The file stays as big, so the seed still
takes longer than the 20 ms indent budget, which is what the test is about.

## Evidence (helium, 24 cores, 2026-12-07)

"Starved" means the test binary pinned to one core beside 5 busy loops.

- Before the fix, starved: 2 of 3 passed; the third failed with the gate's
  assertion at `auto_indent_host_tests.rs:190` after 5.72 s.
- After the fix, starved, while `cargo nextest run --workspace --profile ci`
  was running: 20 of 20 consecutive runs passed, 12.95 s to 18.46 s each, load
  average 40 to 44.
- That suite run: 13677 tests, 13674 passed, 3 failed, all in `fe-workbench`
  (`first_party_blocks` twice, `layout_stability` once), which this test-only
  change in `fe-gpui` does not touch.
