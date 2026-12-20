---
task_uid: "01ma9554rs9gt3vbf4sa26kf7v"
task: "T2625"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo deny check advisories reports no RUSTSEC-2026-0691, -0692 or -0693"
    required: true
    manual: false
  - id: "C2"
    text: "cargo tree -i wasmtime shows a single wasmtime version (\u003e=48.0.12) shared by kiln-plugin and tree-sitter"
    required: true
    manual: false
---

# Bump wasmtime 48.0.11 to 48.0.12 for RUSTSEC-2026-0691..0693 (GH CI deny red on main since 12-18; blocks the v0.4.0 release)

## Problem

GitHub CI `deny` on main has been red since run 50315428899 (b54494e82, 12-18 14:27Z): `advisories FAILED`
for RUSTSEC-2026-0691, -0692 and -0693 against wasmtime 48.0.11; fixed in >=48.0.12. (The
"override toolchain 1.98.1-x86_64-unknown-linux-musl is not installed" line before it is noise: the
action's image installs 1.98.1 itself.) 0.4.0 must not ship the vulnerable wasmtime.

## Fix

Same as T2366 (d9ef20e71): raise the floor in Cargo.toml (wasmtime and wasmtime-wasi, lines ~286-287) to
"48.0.12" and `cargo update -p wasmtime --precise 48.0.12`, moving wasmtime-wasi and
wasmtime-c-api-impl (tree-sitter's wasm feature) with it so the tree keeps ONE wasmtime. If 48.0.12 is
not the fixing version, take the lowest 48.0.x the advisories name as patched.
