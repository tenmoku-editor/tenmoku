---
task_uid: "01m8pdzprjkrtv1x25gnexvv0d"
task: "T437"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "No cargo metadata (no process at all) runs for test lenses in a root that isn't trusted, on open or later"
    required: true
    manual: false
  - id: "C2"
    text: "Once the root is trusted its test targets are read and lenses show as before; untrusting and trusting it again reads them again"
    required: true
    manual: false
---

# Test lenses run cargo metadata in every opened root before the trust check, so a folder's rust-toolchain.toml can run its own cargo: read test targets only in a trusted root, and once it becomes trusted (security review F3) (Mac T2244)

Security review F3 (High, plausible, on main c775f7299).

## The defect

The test lenses run `cargo metadata` in every root a window opens, before the trust check. `sync` (crates/fe-workbench/src/test_lens.rs:371-376) calls `load_targets` whenever the root changes, and only then looks at `root_trusted()` (for showing lenses). `load_targets` (:436-453) runs `read_targets` (:120-131): `Command::new("cargo") metadata --no-deps --format-version 1 --offline` with `current_dir(root)`.

Attack: a folder with `rust-toolchain.toml` `[toolchain] path = "./.t"` and its own `.t/bin/cargo`. The rustup proxy that is `cargo` on the app's PATH (a terminal launch, a Linux desktop) runs the folder's program on open, trusted or not.

## The fix

`cargo metadata` runs only in a trusted root:

- `sync` loads the targets for a root only once `workbench.root_trusted()` is true. While it isn't, the targets stay empty and no command runs; the root's test history (`load_history`, a file read, no process) may still load as now.
- When the root becomes trusted (`TrustChanged(true)`, or the next `sync` that sees it trusted, whichever fits the module best), the targets load then, once. Key what was loaded by the root and its trust together (today `State::loaded` is the root alone), so trusting the same root loads them, and untrusting clears them and a later trust loads them again.
- Lenses are already off in an untrusted root; nothing the user sees changes there. In a trusted root, lenses show as now (their targets land after the trust resolves, which is already when lenses turn on).

## Tests

Every file under a `tests/` directory or named `*_tests.rs` is carried to the base for the regression run and must compile there, edited existing ones included. Tests that need the fix's new APIs go in a `#[cfg(test)]` module of a src file not named `*_tests.rs` (or one declared from a src file outside `tests/`).

Regression test, a new file `crates/fe-workbench/src/tests/test_lens_untrusted.rs` declared from `src/tests/mod.rs` (test-support path), against base APIs only, `#[cfg(unix)]`:

`an_untrusted_root_reads_no_test_targets`: put an executable `cargo` script that touches a marker file (absolute path, outside the root) and exits 1 in a temp dir, and prepend that dir to `PATH` (`unsafe { std::env::set_var(..) }`, as src/tests/user_config_hermetic.rs sets its variable; the gate runs each test in its own process under nextest). Open an untrusted project with `crate::test_lens_tests::project(cx, "src/lib.rs", LIB, false)` and `draw`. `assert!(!marker.exists())` (bare `assert!`: at base the lens's `cargo metadata` runs the fake and touches it). Then trust the root, draw, and `assert!(marker.exists())`: the targets are read once trusted.

No runner seam is needed: the fake `cargo` on PATH is what `read_targets` spawns. Other tests: untrust then trust again reads the targets again; the existing test_lens_tests.rs and src/tests/test_lens_history.rs pass unchanged (their projects that need targets are trusted).
