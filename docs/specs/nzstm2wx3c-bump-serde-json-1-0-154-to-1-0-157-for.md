---
task_uid: "01m9dj2yyrzx4jw0nzstm2wx3c"
task: "T2462"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Cargo.lock has serde_json at \u003e= 1.0.157 and Cargo.toml floors serde_json at 1.0.157"
    required: true
    manual: false
  - id: "C2"
    text: "cargo deny check advisories reports none of RUSTSEC-2026-0649, RUSTSEC-2026-0650 or RUSTSEC-2026-0659"
    required: true
    manual: false
  - id: "C3"
    text: "cargo deny check licenses bans sources passes"
    required: true
    manual: false
---

# Bump serde_json 1.0.154 to >=1.0.157 for RUSTSEC-2026-0649, -0650 and -0659 (GH CI deny red on main; blocks the v0.4.0-preview.5 tag)

GitHub CI's `deny` job is red on main (run 48222796345 on fbbc6bfa3, the v0.4.0-preview.5 commit, and every main run since): three new serde_json advisories, RUSTSEC-2026-0649 (RawValue from a Map skips validation), RUSTSEC-2026-0650 (stack overflow parsing a Value from untrusted input) and RUSTSEC-2026-0659 (bool map key error message), all against serde_json 1.0.154 in Cargo.lock. Each one's fix is "upgrade to >=1.0.157". This blocks tagging v0.4.0-preview.5, whose tag script requires check and deny green (precedent: T2366, the wasmtime bump that unblocked preview.3).

Do: `cargo update -p serde_json` so Cargo.lock has serde_json at the latest 1.x (>= 1.0.157). Raise the workspace floor in Cargo.toml from `serde_json = "1"` to `serde_json = "1.0.157"` so the lock can't drift back.

No code change is expected. If the new patch release needs one, keep it to the smallest edit and say why in the commit.

Run `cargo deny check advisories` locally before `rgt finish`. If an advisory other than these three fails, report it in Implementation notes rather than adding an ignore.

## Implementation notes

- serde_json 1.0.154 -> 1.0.157 in Cargo.lock; Cargo.toml floor raised to 1.0.157. No code change.
- `cargo deny check advisories` ok. It warns that serde, serde_core, serde_derive, async-executor and pin-project-lite are yanked; these are not failures and were left alone.
