---
task_uid: "01m94r7g5hy5k3ebj12vvkpnmj"
task: "T522"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test keeps proving that each charge moved the deadline once and that an invoke answered past the unmoved deadline succeeds"
    required: true
    manual: false
  - id: "C2"
    text: "It passes 50 of 50 runs while another cargo nextest run loads the machine"
    required: true
    manual: false
---

# Flaky test: kiln-plugin commands an_invoke_after_a_wait_charged_elsewhere_has_what_is_left_of_the_share has 50 ms of margin, so it fails under gate load

Stack 294's macOS gate (12-06, ~11 min nextest under load) failed once on
`kiln-plugin commands::tests::an_invoke_after_a_wait_charged_elsewhere_has_what_is_left_of_the_share`
(added by T2367, argon T518): `assertion failed: state.deadline.unwrap() > returned` at
kiln/crates/kiln-plugin/src/commands.rs:1080. It passes alone (3 of 3).

## Cause

The call's deadline starts 50 ms out. Both the 600 ms wait and the 150 ms invoke wait are charged and
move the deadline, so it ends at about `started + 50 ms + spent`, while `returned` is
`started + spent + scheduling slack`. The only margin is the original 50 ms; under load the slack
between the last charge and `Instant::now()` exceeds it. The production behaviour is right: a call
with 50 ms of its own left may run out right after an invoke returns.

## The fix

Test-only. Keep what the test proves (each charge moved the deadline once; the invoke answered past
the unmoved deadline still succeeds) with a margin that tolerates load: e.g. start the deadline
further out relative to `late`, or assert `state.deadline == deadline + spent` and compare `returned`
against the unmoved deadline instead of the moved one. No regression test (a test-only fix can't fail
at base on demand); prove it with repeated runs under load (e.g. 50 runs while another nextest runs).
