---
task_uid: "01m9xd5bn4tz00y2ftmkgh1tc4"
task: "T2514"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "In T2509's finish gate (run 01m9xacbdxvnmhk0mztec7cf4a, 12-15, load ~30) the test failed at crates/fe-workbench/src/tests/query_results_view.rs:191: Cancel took 3.1 s wall-clock against a hard 1 s limit. Keep what the test proves (sql.cancel stops the never-ending second page, the state reads Cancelled and the loaded rows stay) without a wall-clock bound load can exceed: drop the elapsed assert, or bound it far above any load (e.g. well under the query's own never-ending runtime). Test-only; no production change."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: the test passes 20 times under load (cargo nextest run -p fe-workbench -E 'test(cancel_stops_a_slow_page)' --stress-count 20 beside a parallel build); the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: fe-workbench tests::query_results_view::cancel_stops_a_slow_page panics 'assertion failed: cancelled.elapsed() < 1s' under gate load
