---
task_uid: "01m8skzwpkx6txxtzq79w4tb8a"
task: "T2255"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1907

Findings of the review of T1907 that don't block the merge (below merge.block_severity):

- F2 medium crates/fastedit/src/app_icon.rs:32: The guard still suppresses the fallback without establishing a configured icon resource. It accepts CFBundleIconFile anywhere in the plist, including a comment, and never checks its value. A bundle naming MissingIcon with an unused Resources/Tenmoku.icns therefore skips setting the icon despite having no resource for its configured icon.
  fix: Read the actual CFBundleIconFile value and verify the resource it names before skipping the fallback. Add cases for a commented-out key and a key naming a missing resource.
  instances: crates/fastedit/src/app_icon.rs:32
