---
task_uid: "01m9wq8xdrs1qnt63nxm039wxf"
task: "T2509"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "ProjectPanel records every row when it joins the selection, including the intermediate rows a shift-range adds, keeping surviving rows' order when a range is extended or shrunk (T2321 codex review 42c0f2 F4, project_panel.rs:2081, 1123, 2024)."
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests in tests::compare_files (appended to the existing file, not a new module, so src/tests/mod.rs is untouched: it is held by T2447): after the range-selection sequence in F4, Compare Selected puts the earlier-joined row left and the later right; a deselected and reselected row moves to the end. The regression test uses only APIs on main before this fix, so it compiles when carried to the base."
    required: true
    manual: false
---

# Compare Selected: rows added by a shift-range selection take their side in the order they joined the selection, not reversed (T2321 review F4)
