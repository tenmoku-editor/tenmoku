---
task_uid: "01m7djr500jacpnh9gmxz88nrm"
task: "T366"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Test in crates/fe-workbench/src/lane_record_tests.rs: a root switch while the worker hasn't answered the departing root's take, with lane 1 work pending, writes that work into the departing root's record once the worker answers"
    required: true
    manual: false
---

# Lane record: a root left while its lock or record is still being read keeps its live work (T361 F15)

# Lane record: a root left while its lock or record is still being read keeps its live work

Follow-up of T361 (agent lanes card 7), its round-2 review finding F15 (medium).

## The problem

`Workbench::claim_lanes` writes the departing root's record a last time before the store starts afresh for the new root, but only once the owner holds the lock with the record read (`Record::Held`). While the lock is still being taken and the record read (`Record::Taking`), or after a read failed (`Record::Failed`), there is no record token, so the work lane 1 holds then (its chat turns and Apply's proposals), and any lanes opened while the folder was untrusted that were waiting on the first read, are dropped with the store instead of being saved under the departing root. (T361 already refuses new lanes while the lock is being taken, so external lanes can't be opened in that window.)

## The fix

Keep the outgoing store's claim alive until its load can be reconciled: snapshot the departing store's record (`Workbench::lane_record`) at the switch, keep its `OwnerGuard` and the pending `Take`, and when the worker answers, merge the snapshot as the live side into the record read (`LaneStore::adopt_record` on a scratch store), queue the save under the old claim's token, then give the guard back. A busy reply drops the snapshot (another process owns the root); a failed read leaves the record as it is.

## Scope

- crates/fe-workbench/src/lane_record.rs
- crates/fe-workbench/src/lanes.rs
- crates/fe-workbench/src/lane_record_tests.rs

## Implementation notes

- Reused `LaneStore::adopt_record` on a scratch store (built from the departing snapshot via `adopt_record` too), `Workbench::lane_record` for the snapshot, and the existing take reply path (`took`). The patch recheck moved out of `taken` into `recheck_patches` and both paths use it.
- Only `Record::Taking` keeps its claim (`Departing` in lanes.rs). `Failed` (read failed, record left as it is) and `Unlocked` (no lock) have nothing to save into, so they are dropped as before.
- Known edge: while a departing claim waits for the worker, the old root is still claimed in `LaneOwners`, so switching straight back to it before the reply makes the window's own store `Local` until the next claim.
