---
task_uid: "01m9b5fp58y17ckfzwd87nsh81"
task: "T869"
rev: 2
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "Review F4 of T1753: project-tree drag hover state is computed from consistent, current layout measurements (row count, content height and clamped scroll offset of the same frame), including after a spring-open expansion, a listing change and scroll-offset clamping. A stationary-pointer test in crates/fe-workbench/src/tests/project_drag.rs spring-opens a folder holding many subfolders and checks that, right after the resulting layout and without an extra forced redraw, the highlight and the drop destination are both the row under the pointer"
    required: true
    manual: false
  - id: "C2"
    text: "Review F6 of T1753: the drag uses the panel bounds recorded at layout from drag start onward, so a drag that leaves the sidebar in its first threshold-crossing move highlights no drop target, and a panel resize beneath a stationary pointer updates the hover. Tests in crates/fe-workbench/src/tests/project_drag.rs cover the single-move drag outside the sidebar and the resize beneath a stationary pointer"
    required: true
    manual: false
  - id: "C3"
    text: "The existing project_drag tests still pass"
    required: true
    manual: false
---

# Follow-ups from review of T1753 (Mac T2175)

Findings of the review of T1753 that don't block the merge (below merge.block_severity):

- F4 medium crates/fe-workbench/src/project_panel_drag.rs:185: Hover geometry still becomes incorrect when the row count changes. settle_drag_drawn runs before layout updates last_item_size, so this division combines the previous frame's content height with the new row count. For example, spring-opening a folder containing many subfolders can highlight a child while the stationary pointer remains on the parent, and start that child's timer. Releasing then drops onto the parent despite the child highlight. The added scrolling test keeps the row count constant and misses this case.
  fix: Calculate hover state from consistent, current layout measurements, including after expansion, listing changes, and scroll-offset clamping. Add a stationary-pointer test that spring-opens a folder containing many subfolders and verifies the highlight and drop destination immediately after the resulting layout, without an extra forced redraw.
  instances: crates/fe-workbench/src/project_panel_drag.rs:185, crates/fe-workbench/src/project_panel_drag.rs:256, crates/fe-workbench/src/project_panel_drag.rs:264, crates/fe-workbench/src/project_panel.rs:1505

- F6 low crates/fe-workbench/src/project_panel_drag.rs:170: A newly started drag assumes the pointer is inside the panel until another mouse move supplies bounds. Dragging a nested file directly outside the sidebar in one threshold-crossing move therefore highlights the project root as the drop target, although releasing there performs no drop. Bounds also remain stale after panel resizing until the next mouse move.
  fix: Record the panel's bounds during layout and use those bounds from drag start onward. Cover a single-move drag outside the sidebar and a panel resize beneath a stationary pointer.
  instances: crates/fe-workbench/src/project_panel_drag.rs:137, crates/fe-workbench/src/project_panel_drag.rs:160, crates/fe-workbench/src/project_panel_drag.rs:170

## Implementation notes

- `settle_drag_drawn` (settling during render, against the previous frame's
  measurements) is gone. A `canvas` as the panel's last child records the
  panel bounds, list bounds and row height of the frame (`drag::Layout`), then
  defers a settle, which redraws only if the hover changed. `Drag::bounds` is
  replaced by that record.
- Reused: gpui's `canvas`, `UniformListScrollHandle`, and the existing
  `project_drag` test helpers.
- The resize test shows and hides the status bar: gpui's test window reports
  the pointer at the origin after a window resize.
