---
task_uid: "01m927he2btwv823bhbqrvmafc"
task: "T822"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T730

Findings of the review of T730 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/tests/editorconfig_max_line_length.rs:214: The regression test still calls painted_ruler_xs, which is absent from the pre-T1424 base. Transplanting the test there therefore fails to compile instead of demonstrating the missing ruler through a failing behavioral assertion.
  fix: Use a base-compatible way to observe the painted rulers and verify that the transplanted test compiles and fails its behavioral assertion at the pre-T1424 base.
  instances: crates/fe-workbench/tests/editorconfig_max_line_length.rs:214

- F3 low crates/fe-gpui/src/element/rulers.rs:57: Production ruler paints still update thread-local test instrumentation on every draw. Reusing the vector reduces allocations but retains the thread-local access, borrow, and bounds copying, and can still allocate when capacity grows.
  fix: Keep the painted-ruler instrumentation out of production builds, such as with a test-support feature enabled by the integration test.
  instances: crates/fe-gpui/src/element/rulers.rs:57

## Implementation notes

- F1: the test reads rulers from gpui's `Window::painted_quads()` (theme `ruler` colour, thin quads), which exists at the pre-T1424 base, so it fails on an assertion there, not on compile.
- F3: the ruler `PAINTED` instrumentation is `#[cfg(test)]` like whitespace.rs; `fe_gpui::painted_ruler_xs` is removed.
