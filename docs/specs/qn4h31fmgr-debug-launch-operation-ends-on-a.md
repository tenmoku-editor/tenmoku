---
task_uid: "01m7fve6wgmjkvwyqn4h31fmgr"
task: "T664"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-dap emits a configuration-complete marker after configurationDone is answered, and the workbench relays it"
    required: true
    manual: false
  - id: "C2"
    text: "the launch operation in debug_runs.rs ends on that marker; a Stopped event before configuration completes leaves it running"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-dap/tests/configuration_complete.rs and src/tests/debug_launch_operation.rs fail at base and pass with the fix"
    required: true
    manual: false
---

# Debug launch operation ends on a configuration-complete signal from fe-dap, not on an early Stopped (T1848 F1) (Mac T1878)

Review follow-up of Mac T1848 (helium T659) F1, medium, carried as a known limit in its C3.

The launch operation in crates/fe-workbench/src/debug_runs.rs ends on a Stopped event that can arrive before configuration completes, because fe-dap gives the workbench no configuration-complete signal. Add one (a DebuggerEvent or SessionState marker in crates/fe-dap/src/session.rs, relayed by crates/fe-workbench/src/debug_session.rs), and end the launch operation on it in debug_runs.rs.

Regression tests in new files: crates/fe-dap/tests/configuration_complete.rs (the fake adapter stops before configurationDone's answer; the marker comes after configuration completes) and crates/fe-workbench/src/tests/debug_launch_operation.rs (declared from src/tests/mod.rs: a stop before configuration completes leaves the launch operation running until the marker). Both fail at base.

Platform: Linux-OK (headless, fake adapter).

## Implementation notes

- The marker is a new `DapEvent::Configured`, emitted from the actor's `configuration_complete`, so it
  also covers adapters without `configurationDone` and the `initialized` grace. The workbench relays it
  as `DebuggerEvent::Configured`; `debug_runs.rs` ends the operation on it (or on give-up or session end),
  no longer on a state change.
- Scope was widened (rev 2) to `session/actor.rs` (the emitter), `debug_gutter.rs` and `debug_panel.rs`
  (exhaustive matches), and the two existing test files.
- Tests reuse `fe_dap::fake` and the `tests/debug_session.rs` workbench harness (four helpers made
  `pub(crate)`). Both new tests use only APIs the base has, so they fail there by assertion;
  `tests/debug_runs.rs` therefore no longer asserts the configured end, which the new workbench test does.
