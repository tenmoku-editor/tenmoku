---
task_uid: "01m8v9pcdzbmmmxjeyhtgbczrm"
task: "T2327"
rev: 2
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

# Windows CI Clippy: T2055's remote window helpers are dead code on Windows (remote_window.rs, workbench_root.rs, remote_pill.rs, tests/mod.rs active_path)

Main CI run 46850741364 (main 0bbf7d14c, T2055) fails the windows job at Clippy
(`-D warnings`, dead code). T2266 fixed T2060's share; these are T2055's remote
window helpers, which are used only from Unix-only callers:

- `crates/fe-workbench/src/remote_window.rs`: unused import at :41 (`Path`/`PathBuf`), `link_of` :493, `connect_remote` :510, `settle_file_window` :740, `open_file` :779, `folder_window_above` :806, `open_in` :830
- `crates/fe-workbench/src/workbench_root.rs:199` `set_remote_root`
- `crates/fe-workbench/src/remote_pill.rs:364` `said`, `link`, `menu_items`
- `crates/fe-workbench/src/tests/mod.rs:372` `active_path` (test build)

## Fix

Gate each with the same `cfg` as its callers (or move it into the cfg'd block
that uses it). Don't add blanket `allow(dead_code)`. If remote windows are meant
to work on Windows and a caller is wrongly Unix-only, say so in a block note
rather than widening the feature here. No Unix behaviour change.

## Scope and evidence

Clippy stops at the first crate that fails, so more Windows-only dead code may
show once these are gated. If it's in other files, block with the list and the
lead widens the scope. Prove it with a draft PR from a `ci/*` branch, as T2266
did, and cite its run id. Locally, `cargo clippy --workspace --all-targets
-- -D warnings` stays clean on macOS.

## Also: notebook.rs test helpers (main CI run 46879003579, main after T2266)

The same windows Clippy step also fails on `crates/fe-workbench/src/notebook.rs`
(from T1980, notebook cells II): `#[cfg(test)] fn kernel_of` (:2039) is never used
and `pub(crate) use tests_support::*;` (:2071) is an unused import on Windows,
because their only callers are Unix-only tests. Gate them to match their callers
(e.g. `#[cfg(all(test, unix))]`), with no `#[allow(dead_code)]`. notebook.rs is
added to the scope for this.
