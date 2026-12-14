---
task_uid: "01m9kx8md8mwckb9qxkbp4r86m"
task: "T2487"
rev: 2
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/lib/update-signing.sh holds the one key-handling and feed-signing helper (taking the key out of the environment, signing on stdin only, checking the reported public key, cleaning up on failure); scripts/velopack-pack.sh and scripts/build-tenmoku-server.sh both source it, and rg finds no second definition"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/test-velopack-pack.sh passes"
    required: true
    manual: false
  - id: "C3"
    text: "scripts/test-release-workflow.sh passes"
    required: true
    manual: false
---

# Follow-ups from review of T2049

Findings of the review of T2049 that don't block the merge (below merge.block_severity):

- F3 low scripts/build-tenmoku-server.sh:139: The signing implementation still duplicates take_private_key and sign_feed in scripts/velopack-pack.sh:94 and :102. Implementation notes now document the scope constraint and proposed follow-up, but the previously requested extraction remains undone.
  fix: Extract the shared key-handling and signing helper and use it from both scripts, preserving failure cleanup and the nonempty-signature check; obtain the scope adjustment needed for that extraction.
  instances: scripts/build-tenmoku-server.sh:64, scripts/build-tenmoku-server.sh:139

## Implementation notes

- `scripts/lib/update-signing.sh` (sourced, not executable) has `take_private_key`,
  `private_key_source` and `sign_feed`. It replaces three copies: the `--linux` path and the
  macOS spike path of `velopack-pack.sh`, and `build-tenmoku-server.sh --sums`.
- `build-tenmoku-server.sh` now also takes `TENMOKU_UPDATE_PRIVATE_KEY_FILE` (and takes it out
  of the environment), as `velopack-pack.sh` does.
- `sign_feed` leaves no `.sig` on any failure and refuses an empty or missing one, so
  `velopack-pack.sh` gains the nonempty check.
- `velopack-pack.ps1` keeps its own PowerShell signing code.
