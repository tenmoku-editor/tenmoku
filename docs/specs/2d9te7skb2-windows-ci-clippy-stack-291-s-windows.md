---
task_uid: "01m8wwc41vmv27md2d9te7skb2"
task: "T2357"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "GH CI windows Clippy passes on a draft PR from a ci/* branch (cite its run id), with Windows Test reached"
    required: true
    manual: false
  - id: "C2"
    text: "cargo clippy --workspace --all-targets -- -D warnings is clean on macOS, and no #[allow(dead_code)] is added for these items"
    required: true
    manual: false
---

# Windows CI Clippy: stack 291's Windows-only dead code (fe-git lib.rs git helper, notebook_images.rs, notebook.rs segments, process_picker.rs, tests/debug_attach.rs)

Main CI run 47002964685 (main 6715a0562, T2327 plus stack 291) fails the windows job at Clippy (`-D warnings`). T2327 cleared T2055's share against the main of that time. Stack 291's host-gated cards (debugger attach T496, notebook images T699, and others) were checked on Linux only, and they bring new Windows-only dead code:

- `crates/fe-git/src/lib.rs:542` `fn git` (test helper) is never used (fe-git lib test)
- `crates/fe-workbench/src/notebook_images.rs`: `released` :100, `retired` :111, and the items at :118 and :133 are never used
- `crates/fe-workbench/src/notebook.rs:2080` `CellState::segments` is never used
- `crates/fe-workbench/src/process_picker.rs`: items at :239, :247 and :409 are never used
- `crates/fe-workbench/src/tests/debug_attach.rs`: unused imports at :10 (`AdapterTransport`, `StartRequest`), :15 (`serde_json::Value`), :20 (`launch`, `AdapterRef`, `Cwd`, `LaunchConfig`, `Pid`, `Request`, `Source`, `variables::Values`); items at :71, :74 and :97 are never used

The log is in `gh run view --job 143900326151 --log` (rg for `-->`).

## Fix

Gate each item with the same `cfg` as its callers, or move it into the cfg'd block that uses it, as T2327 did. Don't add a blanket `allow(dead_code)`. If one of these features (process attach, notebook images) is meant to work on Windows and a caller is wrongly Unix-only, say so in a block note rather than widen the feature here. No Unix behaviour change.

## Scope and evidence

Clippy stops at the first crates that fail (fe-git and fe-workbench lib tests here), so more Windows-only dead code may show once these are gated. If it is in other files, block with the list and the lead widens the scope. Prove it with a draft PR from a `ci/*` branch, as T2327 did, and cite its run id. Locally, `cargo clippy --workspace --all-targets -- -D warnings` stays clean on macOS.

## Implementation notes

- Each item is gated like its callers, which are all Unix-only tests: `cfg(unix)` on fe-git's test `git` helper and on `debug_attach.rs`'s picker helpers, `Sleeper` and imports; `cfg(all(test, unix))` on `CellState::segments`, the `notebook_images` test readers and the process picker's test accessors. `set_ptrace_scope` stays in an ungated `impl`.
- Only test code was gated: no Windows feature turned out to have a wrongly Unix-only caller.
- A Windows cross-clippy on macOS (stubbed C toolchain, `--workspace --all-targets --keep-going`) is clean.
