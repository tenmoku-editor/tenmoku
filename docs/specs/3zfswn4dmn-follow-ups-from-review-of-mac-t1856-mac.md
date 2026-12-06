---
task_uid: "01m969f47q69qj6z3zfswn4dmn"
task: "T838"
rev: 1
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "F2: a Debug Test invoked while an earlier one's adapter or session resolution in start_debug_configuration is pending invalidates that earlier start through to session creation (a shared start generation, or invalidation hooked in debug_session.rs); a deterministic test holds A's adapter resolution, invokes B, releases A, and A never launches, for both pytest and Cargo"
    required: true
    manual: false
  - id: "C2"
    text: "F4: RootChanged and RootClosed invalidate pending debug tests through a monotonic root/request generation carried through cursor and failure resolution and build completion; regressions for A -\u003e B -\u003e A during resolution and during a Cargo build show the old request never launches"
    required: true
    manual: false
  - id: "C3"
    text: "the fe-workbench debug_test and test_commands tests pass and clippy --all-targets is clean"
    required: true
    manual: false
---

# Follow-ups from review of Mac T1856 (Mac T2354)

Findings of the review of T1856 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-workbench/src/debug_test.rs:437: Staleness protection still ends before the actual launch. start_debug_configuration asynchronously resolves adapter/session options using the debugger's separate start ID. If test A reaches that stage, then test B is invoked while A's adapter lookup is pending, B only increments DebugTests.current; A remains the debugger's current start and can launch while B resolves or builds. This affects both pytest and Cargo. The added regression delays test resolution, not adapter resolution, so it misses this remaining F2 case.
  fix: Use a shared start generation through actual session creation, or invalidate the older pending debugger start when a newer Debug Test is invoked. Add deterministic coverage that holds A's adapter resolution, invokes B, then releases A and verifies A never launches.
  instances: crates/fe-workbench/src/debug_test.rs:321, crates/fe-workbench/src/debug_test.rs:437, crates/fe-workbench/src/debug_test.rs:520

- F4 medium crates/fe-workbench/src/debug_test.rs:480: Root changes do not invalidate the debug-test generation; checks only compare the current path with the captured path. Start a test build in A, switch to B, then return to A before the build finishes: terminal tasks survive root changes, the generation remains current, and the old build launches unexpectedly. Pending cursor and failure resolutions have the same problem. The ordinary debugger's RootChanged handler cannot cancel these requests because they have not entered its starting state.
  fix: Invalidate pending debug tests on RootChanged and RootClosed using a monotonic root/request generation, and carry that generation through resolution and build completion. Add regressions for A → B → A during both resolution and a Cargo build.
  instances: crates/fe-workbench/src/test_commands.rs:168, crates/fe-workbench/src/test_commands.rs:183, crates/fe-workbench/src/debug_test.rs:396, crates/fe-workbench/src/debug_test.rs:407, crates/fe-workbench/src/debug_test.rs:480


F3 (Debug lens accessible node) is dropped: T1964 (b9488ac47) fixed it; fe-gpui/src/view/lens_a11y_tests.rs:115-142 covers it.
F2 needs an invalidation hook in debug_session.rs start_debug_configuration (:1382).

## Implementation notes

- F2: `start_debug_configuration` returns the debugger's start id; `DebugTests` keeps it (`Generation::started`) and a newer debug test gives it up (`give_up_debug_start`), so an older start pending on its adapter resolution launches nothing.
- F4: `RootChanged`/`RootClosed` bump the debug-test generation, which cursor, failure and build completion already check.
- Tests reuse `ResolveGates` and `lane_record_tests::set_root`; new test-only `AdapterHolds` in debug_session.rs holds adapter resolution.
