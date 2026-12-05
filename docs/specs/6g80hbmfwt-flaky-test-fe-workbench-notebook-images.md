---
task_uid: "01m8x485zedpxcwf6g80hbmfwt"
task: "T513"
rev: 2
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The no-pictures check runs before run_all, with a comment saying why"
    required: true
    manual: false
  - id: "C2"
    text: "30 consecutive nextest runs of notebook_images_tests pass on a Linux host"
    required: true
    manual: false
---

# Flaky test: fe-workbench notebook_images_tests::clear_outputs_drops_decoded_images asserts no picture before waiting, but a fast kernel has decoded both inside run_all (fails every GH Linux run)

Flaky test: `fe-workbench notebook_images_tests::clear_outputs_drops_decoded_images` (crates/fe-workbench/src/notebook_images_tests.rs) failed the same way in both GitHub CI Linux runs on main after stack 291 landed (run 47013310210 after T1714, run 47020059733 after T2352). It panicked at notebook_images_tests.rs:347:5 with `assertion left == right failed, left: 2, right: 0`, after 0.83 s and 1.32 s. It passed when stack 291 (Mac T1981 / host T699, 96bbdbef7) was gated on a Linux host. Its sibling `closing_the_editor_drops_decoded_images` passes in the same runs.

Cause (test-only, not a leak): line 347 is the test's first `assert_eq!(notebook_images::live(), 0)`. It runs right after `run_all`, before `until(cx, "two pictures", ...)` and well before Clear Outputs is dispatched (line 350). `run_all` dispatches `notebook.run_all` and then `draw`s (notebook_tests.rs `run`). The kernel is a real `python3` that answers from threads of its own (`allow_parking`). On the GitHub runner, Python starts and runs the cell, and both `display(png(30, 30))` images arrive, within that dispatch-and-draw. The hub's decodes run on the test executor. `LIVE` counts `Picture`s on this thread and goes up only in `OutImage::decoded`. So `live() == 2` at line 347 means both pictures were already decoded before the test looked. Nothing has been cleared at that point, so this says nothing about Clear Outputs. The later checks of the drop (lines 351-355 and 363-366) never ran. The sibling has no "none yet" assert, which is why it passes.

Fix (test-only, notebook_images_tests.rs): check that no picture is alive before the run starts. Move the `live() == 0` assert above the `run_all(...)` call, where no kernel exists yet, or drop it. Add a one-line comment saying a fast kernel can finish the cell inside `run_all`'s draw. Leave the rest of the test as it is: the waits for "two pictures", the asserts right after Clear Outputs and Restart (synchronous drops, so race-free), and the atlas checks. Don't touch `notebook_images.rs` or `notebook.rs`: Clear Outputs (`Cell::clear` replaces the `Output`, then the hub's `refresh` → `images::release`) is not shown to be wrong.

No regression test (test-only fix). Prove it with repeated runs: 30 consecutive `cargo nextest run -p fe-workbench -E 'test(notebook_images_tests::)'` runs pass on a Linux host, and the GitHub CI Linux job passes. Before the fix, temporarily put a sleep of about 1 s between `dispatch("notebook.run_all", ...)` and the old assert. This reproduces `left: 2` deterministically on any machine with python3, which confirms the cause. Don't commit the sleep.
