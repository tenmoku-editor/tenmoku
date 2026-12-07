---
task_uid: "01m98z73edhnh42hct84rhfgzp"
task: "T858"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test keeps proving that the wait was charged to the share, that the deadline moved by exactly the charge, and that an invoke answered past the unmoved deadline succeeds"
    required: true
    manual: false
  - id: "C2"
    text: "It passes 50 of 50 runs while another cargo nextest run loads the machine"
    required: true
    manual: false
---

# Flaky test: kiln-plugin commands an_interactive_invoke_waits_into_the_program_share has 50 ms of margin, so it fails under gate load (twin of T2376) (Mac T2390)

Same cause as T2376 (landed f8f95f5bd), in the sibling test
`kiln-plugin commands::tests::an_interactive_invoke_waits_into_the_program_share`
(kiln/crates/kiln-plugin/src/commands.rs, about line 1014). It ends with
`assert!(state.deadline.unwrap() > returned)`.

## Cause

The call's deadline starts 50 ms out, and the 200 ms wait charged to the share moves it by
`charged`. So it ends at about `started + 50 ms + charged`, while `returned` is
`started + charged + scheduling slack`. The only margin is the original 50 ms. Under gate load, the
slack between the last charge and `Instant::now()` can exceed it, which is exactly what failed
T2376's twin. The production behaviour is right.

## The fix

The fix is test-only, mirroring T2376. Keep what the test proves:
- the wait was charged to the share (`charged >= late`);
- the deadline moved by exactly `charged`;
- the invoke answered past the unmoved deadline and still succeeded.

Replace the moved-deadline comparison with `returned > deadline` (the unmoved one), as T2376 did.

There is no regression test, because a test-only fix can't fail at base on demand. Prove it with
repeated runs under load.
