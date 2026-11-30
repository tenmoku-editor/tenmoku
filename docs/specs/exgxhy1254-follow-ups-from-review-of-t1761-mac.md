---
task_uid: "01m8n631brrzk4tjexgxhy1254"
task: "T490"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1761 (Mac T2224)

Findings of the review of T1761 that don't block the merge (below merge.block_severity):

- F2 medium scripts/package-language-pack.sh:147: Removing --mode leaves archive permissions entirely dependent on staged filesystem metadata. On Windows hosts where chmod does not remove executable bits, regular files can still be archived as 0755 instead of 0644. The prior defect remains, and no coverage was added for executable metadata reaching tar.
  fix: Normalize archive modes independently of incoming executable bits, producing 0755 directories and 0644 regular files, and add a regression test where executable regular-file metadata reaches the tar invocation.
  instances: scripts/package-language-pack.sh:147
