---
task_uid: "01m923zdf4eq2fzbpg746mkxyv"
task: "T2366"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Cargo.lock has every wasmtime-family crate at 48.0.11 (one wasmtime in the tree) and Cargo.toml floors wasmtime and wasmtime-wasi at 48.0.11"
    required: true
    manual: false
  - id: "C2"
    text: "cargo deny check advisories reports none of RUSTSEC-2026-0633..0648"
    required: true
    manual: false
  - id: "C3"
    text: "cargo deny check licenses bans sources passes"
    required: true
    manual: false
---

# Bump wasmtime 48.0.10 to 48.0.11 for RUSTSEC-2026-0633..0648 (GH CI deny red on main; blocks the v0.4.0-preview.3 tag)

GitHub CI's `deny` job went red on main 91159ee49 (run 47457080904, 2026-12-05): fourteen new
Wasmtime/Cranelift advisories, RUSTSEC-2026-0633 to -0643 and -0646 to -0648, all against
wasmtime 48.0.10 in Cargo.lock. Each one's fix is "upgrade to >=48.0.11, <49.0.0" (48.0.11 was
published 2026-12-04). This blocks tagging v0.4.0-preview.3, whose tag script requires check and
deny green.

Do: `cargo update -p wasmtime --precise 48.0.11` (and the same for wasmtime-wasi and any other
48.0.10 wasmtime-*, cranelift-*, pulley-* crates that don't follow), so every crate in the
wasmtime 48 family in Cargo.lock is 48.0.11 / its matching cranelift release. Raise the
Cargo.toml floors for `wasmtime` and `wasmtime-wasi` from "48.0.8" to "48.0.11" so the lock
can't drift back. tree-sitter's `wasm` feature links the same wasmtime through
wasmtime-c-api-impl: it must resolve to the same single 48.0.11 (one wasmtime in the tree, see
the Cargo.toml comment above the `wasmtime` line).

No code change is expected. If 48.0.11 needs one (an API change in a patch release), keep it to
the smallest edit and say why in the commit.

Run `cargo deny check advisories` locally before `rgt finish`; if an advisory not in the list
above still fails, report it rather than adding an ignore.
