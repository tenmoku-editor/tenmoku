---
task_uid: "01m92cf7cvtkx1jsb65kxc0ydx"
task: "T2368"
rev: 1
type: "refactor"
complexity: "xs"
criteria:
  - id: "C1"
    text: "icons_scene.rs draws the file-icon scene through scenes.rs check_tree (e.g. check_tree(cx, \"file_icons\", ICONS_SIZE, FILES, \"src/main.rs\")), keeping its file list, size and reveal target as parameters; no duplicated dark/light settings or temp-tree code remains in icons_scene.rs"
    required: true
    manual: false
  - id: "C2"
    text: "The screenshot examples' goldens are unchanged: every icon scene golden matches"
    required: true
    manual: false
---

# Follow-up from review of T2263 (F2): icons_scene.rs uses scenes.rs check_tree instead of its own copy of the dark/light tree scene

## Implementation notes

Reused `scenes::check_tree` (crates/fe-workbench/examples/screenshots/scenes.rs), unchanged.
