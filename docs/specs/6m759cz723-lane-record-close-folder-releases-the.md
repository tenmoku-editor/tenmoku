---
task_uid: "01m7wptw395vnnck6m759cz723"
task: "T392"
rev: 2
type: "bugfix"
complexity: "s"
criteria: []
---

# Lane record: Close Folder releases the root's lanes.lock and record (T361 F19)

Follow-up from T361 review round 8 F19 (lane_record.rs:1142): the lane record now supports Close Folder, which emits RootClosed while the owner keeps the root's lanes.lock and record, so a folder stays locked after Close Folder and later saves can write to the wrong record. Release the lock and drop the store on RootClosed; add a test that another window can take and restore the folder's lanes after Close Folder.
