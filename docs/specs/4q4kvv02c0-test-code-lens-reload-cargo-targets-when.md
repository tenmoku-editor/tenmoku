---
task_uid: "01m7nxycbs89y64q4q4kvv02c0"
task: "T383"
rev: 2
type: "bugfix"
complexity: "xs"
criteria:
  - id: "C1"
    text: "A regression test shows that editing Cargo.toml (adding a target or workspace member) while the project root is unchanged refreshes the lens's cargo targets; it fails at base"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-workbench test_lens passes"
    required: true
    manual: false
---

# Test code lens: reload cargo targets when Cargo.toml or the workspace members change, not only on root change (T367 F2)

Follow-up of T367 review finding F2 (medium, crates/fe-workbench/src/test_lens.rs:347): cargo targets are loaded only when the project root changes, so additions to Cargo.toml / workspace members after the first load are not seen by the test code lens. Reload the targets when the manifest changes (or its generation changes) and invalidate the cached identity. Regression test first.
