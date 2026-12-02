---
task_uid: "01m8tye98rn0rycg5t57mcy89z"
task: "T795"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T681

Findings of the review of T681 that don't block the merge (below merge.block_severity):

- F4 medium crates/fe-workbench/src/tests/project_new_menu/keys.rs:151: The new never-drawn test opens a window with the Project panel visible; GPUI's open_window draws the window before returning, so the Project button's bounds can already be recorded. The later debug_bounds assertion only shows that the button is absent from the current frame after switching to Search, not that no bounds were recorded. The test therefore still does not cover opening the command without previously recorded Project bounds.
  fix: Arrange for another sidebar panel to be visible before the window's first draw, and assert that drawn_action_bounds for the Project button is None before invoking the command; then verify the menu anchors to the newly drawn button.
  instances: crates/fe-workbench/src/tests/project_new_menu/keys.rs:151

## Implementation notes

F4: the never-drawn test now builds its window with Search shown inside the
build closure (before the first draw) and asserts `drawn_action_bounds` for the
Project `+` is `None` first. The window setup repeats the few lines of
`tests::open_with_hosts` (tests/mod.rs:289, outside scope); a `prepare` hook
there would let this share it — follow-up candidate.
