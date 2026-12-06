---
task_uid: "01m92f5ez7dp40w2qzexwn1dy6"
task: "T823"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T732

Findings of the review of T732 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-dap/src/fake.rs:1071: Sending every ready failure ahead of other ready actions breaks the fake's ordered release behavior. For example, if a normal reply and then a failure are both held for termination, the failure is now sent first; the normal reply may also be sent only after the terminated event. Tests using multiple held actions can therefore observe an ordering different from the scripted order.
  fix: Preserve the order of actions released by termination while ensuring the target failure is sent before the end event, and add a test covering mixed held replies and failures.
  instances: crates/fe-dap/src/fake.rs:1071

## Implementation notes

- F1: on `terminate` of a running or stopped program, the fake now acts on the
  released actions in order up to the last failure, then ends the program.
  What follows the last failure still goes after `terminated`. A held resume
  among them fails `notStopped`, as it did when it ran after the end.
- Reused the test `Client` in `src/tests/fake.rs` for the mixed-order test.
- T742 F4 (`tests/configuration_complete.rs`): file not touched; the finding
  is about how an earlier candidate was split.
