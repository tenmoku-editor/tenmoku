---
task_uid: "01m9qjda3z52ck07ksrgmkpc89"
task: "T2497"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2188

Findings of the review of T2188 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/lean_goals_panel.rs:201: Request validity is updated only during Workbench rendering. If the caret moves, the buffer changes, or the panel hides before the next frame, a timer or reply can still run against the previous state. landed compares only the cached Ask, so it accepts that stale reply; the next frame then retains it as the content beneath Waiting. The existing late-reply test always draws after moving the caret and misses this ordering.
  fix: Invalidate requests when the followed state changes, and check current editor, version, caret and visibility before sending and accepting a reply. Add tests that change these states and release the timer/reply before drawing another frame.
  instances: crates/fe-workbench/src/lean_goals_panel.rs:186, crates/fe-workbench/src/lean_goals_panel.rs:201

- F2 medium crates/fe-workbench/src/lean_goals_panel.rs:156: The refresh key contains only visibility, buffer, version and offset. Enabling or restarting Lean while the caret stays still therefore leaves NoServer displayed indefinitely; stopping it after a successful reply leaves the old goals displayed. Replacing the LSP manager also leaves an outstanding task attached to the old manager. The no-server test switches buffers, which masks this missing transition.
  fix: Include manager/session availability and identity in invalidation, or observe their lifecycle changes. Cancel obsolete requests and refresh the visible panel when the session becomes available. Test disabling, enabling and restarting the server without moving the caret or switching buffers.
  instances: crates/fe-workbench/src/lean_goals_panel.rs:156

- F3 low crates/fe-lsp/src/lean_goal_tests.rs:24: The new test fixture duplicates existing helpers: Started and its opening helpers in crates/fe-lsp/src/tests/mod.rs:149, answer at tests/mod.rs:297, and position at tests/hover.rs:26. The implementation notes acknowledge these copies and the shared files being outside scope, so consolidation can be scheduled separately.
  fix: Have the lead schedule the documented consolidation: expose shared test support, parameterize document opening by language, and reuse the fixture, timeout and position helpers.
  instances: crates/fe-lsp/src/lean_goal_tests.rs:24, crates/fe-lsp/src/lean_goal_tests.rs:45, crates/fe-lsp/src/lean_goal_tests.rs:71, crates/fe-lsp/src/lean_goal_tests.rs:100

## Implementation notes

- F1: the panel looks at the active editor, caret, version and visibility
  again before sending an ask and before showing a reply
  (`Workbench::follow_lean_goals`), so a change no frame has drawn yet
  invalidates it.
- F2: the followed key includes the manager's generation and
  `LspManager::lean_session` (new, over `lead_of` and `active_identity`).
  A server's own changes may draw no frame, so the shown panel also looks
  every 500 ms. An LSP status hook in `fe-workbench/src/lsp.rs` (out of
  scope) could replace that timer.
- The manager-replacement case (a new root) is covered by the generation in
  the key but has no test of its own.
- F3, for the lead to file: move the fixture, document opening, timeout and
  position helpers into shared fe-lsp test support. The copies are
  `crates/fe-lsp/src/lean_goal_tests.rs` (`started`, `open`, `answer`,
  `position`), against `crates/fe-lsp/src/tests/mod.rs:149` (`Started`),
  `tests/mod.rs:313` (`answer`) and `tests/hover.rs:26` (`position`). Those
  files are outside this task's scope.
- Reused: the existing panel test harness (`tests::lsp::Lsp`) and
  `active_identity`.
