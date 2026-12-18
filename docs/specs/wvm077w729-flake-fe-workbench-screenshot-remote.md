---
task_uid: "01ma572ykrhmmhzxwvm077w729"
task: "T2583"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "the fe-workbench screenshots example passes remote_pill_reconnecting in five runs in a row, listed in Implementation notes"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-ui's Spinner and the screenshot diff limit are unchanged"
    required: true
    manual: false
---

# Flake: fe-workbench screenshot remote_pill_reconnecting fails at random because the Spinner's angle follows the wall clock; draw the scene under reduced motion

## Problem

The fe-workbench screenshot `remote_pill_reconnecting` passes or fails at random. The pill draws kiln's
`Spinner` (`kiln/crates/kiln-ui/src/spinner.rs:195-200`), whose angle is `spin_angle(EPOCH.elapsed())`,
wall-clock time since first use. Each run catches the ring at a different angle and the diff sits at
about the 0.100% limit. Stack 319's second gate (12-18) failed it by one pixel: 153 of 152000 differ,
0.101%. The same picks passed it in the first gate. It also cost T2263 several finish runs.

## Fix

Draw the scene with the spinner standing still. The Spinner already draws at angle 0 under reduced
motion (`cx.reduce_motion()`), so turn reduced motion on for the remote pill scenes in
`crates/fe-workbench/examples/screenshots/remote_scene.rs`. Use whatever the app uses to override it
(the editor setting behind `reduce_motion_follows_the_system_unless_overridden`). Then regenerate
`remote_pill_reconnecting.png` once. Don't change the Spinner or loosen the diff limit.

This is a test-only fix, so it has no regression test. Prove it with five runs of the fe-workbench
screenshots example in a row, all passing `remote_pill_reconnecting`, and list the runs in
Implementation notes.

## Implementation notes

- `remote_scene.rs` sets gpui's `App::set_reduce_motion(true)`, the override the
  app applies from `workbench.reduce_motion` (`crates/fastedit/src/main.rs:202`),
  around the two remote pill scenes, and restores the previous value after them.
  kiln's `Spinner` then draws at angle 0. The Spinner and the diff limit are
  unchanged; only `remote_pill_reconnecting.png` was regenerated.
- Five runs in a row of `cargo run -p fe-workbench --example screenshots`, on
  macOS, after regenerating the golden:

  | run | exit | `remote_pill_reconnecting` |
  | --- | --- | --- |
  | 1 | 0 | ok |
  | 2 | 0 | ok |
  | 3 | 0 | ok |
  | 4 | 0 | ok |
  | 5 | 0 | ok |
- Follow-up for the lead (outside this scope, not fixed): the first finish gate
  failed `app_icon_tests::whitespace_in_the_icon_name_is_part_of_it`, an
  existing flake. `layout` (`crates/fastedit/src/app_icon_tests.rs:11`) names its
  scratch folder by process id and never removes it, so a reused id finds the
  `" Tenmoku .icns"` an earlier run wrote and line 86 fails. A `tempfile::tempdir`
  per test would fix it.
