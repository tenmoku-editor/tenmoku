---
task_uid: "01m96g1emve97r8xzj8dkjqb9p"
task: "T843"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "F8: the poll reconciles against the buffers actually followed by events and paint (or open_editors schedules reconciliation when it assigns an ID to a newly reachable buffer), so a buffer reachable through a retargeted symlink is opened, watched and painted even when a plugin listed or read it before the poll"
    required: true
    manual: false
  - id: "C2"
    text: "a test in crates/fe-workbench/src/tests/plugin_buffer_scope.rs retargets an outside symlink into a trusted root, lists buffers before the poll, and checks the opened event and a later change are delivered; the fe-workbench plugin tests pass and clippy --all-targets is clean"
    required: true
    manual: false
---

# Plugin buffer scope: a buffer made reachable by a retargeted symlink is followed for events and paint even when a plugin lists it before the poll (T805 review F8)

Follow-up from the review of T805 (plugin buffer scope), carried at approval with findings_override (review 01m928mfhwe3rf6jpt5s4th88g). Medium.

- F8 crates/fe-workbench/src/plugin_bridge.rs:999: the poll compares reachability with assigned IDs rather than with the buffers followed by events and paint. If an unwatched symlink is retargeted into a trusted root and a plugin lists or reads buffers before the next poll, open_editors assigns the newly reachable buffer an ID without scheduling a sync. The sets then match, so the poll never opens or watches that buffer for events or attaches its paint provider until an unrelated sync.
  fix: track the last reconciled reachable state apart from IDs assigned by bridge calls, or schedule reconciliation when open_editors assigns an ID to a newly reachable buffer. Add a test that retargets an outside symlink into a root, lists buffers before the poll, and checks the opened event and later changes are delivered.

## Implementation notes

- `open_editors` (`plugin_bridge.rs`) now calls `plugin_events::reach_changed` when it gives a new
  id, as it already did when it dropped one. Events, paint and diagnostics then follow through the
  existing deferred syncs; those find the id already given, so they schedule nothing further.
- The test reuses `plugin_buffer_scope.rs`'s helpers (`folder`, `open`, `listed`, `type_in`,
  `told_of_a_change`).
