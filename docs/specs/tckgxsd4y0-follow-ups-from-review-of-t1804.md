---
task_uid: "01m8kxzqcfek0383tckgxsd4y0"
task: "T2236"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1804

Findings of the review of T1804 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-workbench/src/lanes.rs:646: Review still leaves some pending work unreachable. Retained turns' new files are skipped because Changeset::proposal returns None for them. Retained existing-file and loose proposals require an open tab with their original BufferId; closing or reopening that file makes Review silently return false. Selecting an unavailable first proposal also prevents reaching later available proposals. The regression test covers only existing files whose original editors remain open.
  fix: Route retained turns through review facilities that support new files and reopening/rebinding existing files, and restore loose proposals into an appropriate editor. Do not let an unavailable first target block other pending work. Add regression tests for retained new files, closed/reopened retained and loose proposals, and an unavailable first target followed by available work.
  instances: crates/fe-workbench/src/lanes.rs:646, crates/fe-workbench/src/lanes.rs:652, crates/fe-workbench/src/lanes.rs:665

## Implementation notes

F2, in `crates/fe-workbench/src/lanes.rs` (`Workbench::review_lane`). Review
tries the shown turn's files, the kept turns' files, then the loose proposals,
and passes over any it can't show; with none, a toast says so.

Reused or extended:

- Existing files of a turn: `Changeset::rebind` follows them to the file
  opened again. `Changeset::observe` now runs for kept turns as they are
  counted, so the hunk memo it needs stays current.
- New files of a kept turn: the AI Changes panel (`Workbench::open_ai_file`),
  the turn put back on it by `show_turn`, split out of
  `LaneStore::set_changeset`.
- Loose proposals: `PatchChange::detach` and `PatchChange::restore`
  (`lane_record.rs`), from the buffer snapshot and proposal last counted with
  the buffer open. An untitled buffer's text comes back in a new buffer made
  through `BufferSet::create`.
- Opening and waiting: `Pane::open` / `open_as_text`, observed as
  `open_ai_file` does it.
- Tests: `crate::tests::toasts`.

Still not reachable from Review:

- A turn's file whose text no longer fits what `Changeset::rebind` requires
  (changed on disk, accepted hunks discarded unsaved, or a stale hunk). It is
  passed over and stays pending.
- Work restored from the lane record that no buffer holds (`LaneWork`'s
  `detached`): restoring it onto buffers is card 8's.
- Not changed here: the lane record still leaves out work whose buffer is gone
  (`lane_record`), so it doesn't survive a restart. `Loose::saved` now holds
  what a loose proposal's would need.
