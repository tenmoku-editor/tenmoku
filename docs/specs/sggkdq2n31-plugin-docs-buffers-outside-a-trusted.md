---
task_uid: "01m91wkn7gf90g2fsggkdq2n31"
task: "T820"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "docs/plugins/authoring.md states that a plugin sees a buffer only when its file is inside a trusted workspace root (or it is untitled in a trusted window), so loose files are hidden, matching fs.read:workspace"
    required: true
    manual: false
---

# Plugin docs: buffers outside a trusted root, loose files included, are hidden from plugins (docs follow-up of T805, Mac T2304)

Docs follow-up of T805 (Mac T2304): T805 makes a plugin see a buffer only when its file is inside a trusted workspace root, or it is an untitled buffer in a window whose root is trusted. That hides loose files (a file opened with no folder, the settings file) from plugins, matching `fs.read:workspace`.

Say so in docs/plugins/authoring.md where `buffer.read` / `buffer.write` and `fs.read:workspace` are described: one or two sentences naming the rule and that loose files are not visible. Split out of T805 so T805 could run beside T806, which also edits authoring.md. Batch with T805 as (Mac T2304).
