---
task_uid: "01ma94q18sj3gq64y5xkt3vfsa"
task: "T2624"
rev: 2
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The Windows release build compiles on the Mac with the stub tools in the spec: cargo check -p fastedit --locked --target x86_64-pc-windows-msvc --bin tenmoku --example sign_update_feed passes (release.yml's Windows build targets; quote the Finished line). Windows clippy --all-targets/-D warnings debt outside this card's scope is a follow-up, not this card's."
    required: true
    manual: false
  - id: "C2"
    text: "On macOS remote.open still opens the Open Remote sheet: fe-workbench's existing remote_connect tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "Off unix, remote.open runs without opening anything and adds no new string, notice or l10n key; the command stays registered on every platform"
    required: true
    manual: false
---

# Windows builds again: fe-workbench gates the remote_connect re-export and the remote.open sheet call on unix like the module (v0.4.0 release failed on windows-x64/arm64, E0432/E0433)

## Problem

The v0.4.0 release run (GitHub Actions run 50591155741, tag v0.4.0 = d46c65480) failed on
windows-x64 and windows-arm64 at "Build the release binary", so the release was not published:

```
error[E0432]: unresolved import `remote_connect`
   --> crates\fe-workbench\src\lib.rs:299:9
299 | pub use remote_connect::{set_host_files, show_connect_sheet, show_connect_under_way};
error[E0433]: cannot find `remote_connect` in `crate`
    --> crates\fe-workbench\src\workbench_commands.rs:2666:20
2666 |             crate::remote_connect::open_connect_sheet(&workbench, window, cx);
note: found an item that was configured out: lib.rs:173 #[cfg(any(unix, test))] mod remote_connect;
```

`mod remote_connect` has been gated `#[cfg(any(unix, test))]` since ceb1d7e5a (T551, Open Remote 3).
45013ad0a (T554, Open Remote 5) added the `remote.open` command calling it ungated, and f39140a44
(T2541, Open Remote 6) added the ungated `pub use`. v0.4.0-preview.9 (12-18) built on Windows; the
Mac gate never compiles for Windows, so neither landing caught it.

## Fix

Open Remote is unix-only (remote_connect's `hosts_of` already returns None off unix). Keep it so:

- `crates/fe-workbench/src/lib.rs`: put `#[cfg(any(unix, test))]` on the `#[doc(hidden)] pub use
  remote_connect::{…}` (its users are tests and the screenshot example's `remote_scene`, which is
  already `#[cfg(target_os = "macos")]`).
- `crates/fe-workbench/src/workbench_commands.rs` `open_remote_command`: gate the
  `crate::remote_connect::open_connect_sheet` call `#[cfg(any(unix, test))]`; off unix the command
  does nothing after `self.ran(cx)` (don't add a new notice or l10n string). Keep the command itself
  so command tables, keymaps and menus stay the same on every platform. Bind any variable that
  becomes unused off unix so Windows clippy stays clean (`-D warnings`).

Don't ungate the modules: remote_connect_hosts and the sheet are unix-only by design.

## How to check (no Windows lane)

Cross-target clippy on the Mac (the x86_64-pc-windows-msvc target is installed). Grammar build
scripts and gpui need three stub tools, as scripts outside the repo (e.g. under $TMPDIR):

- `CC_x86_64_pc_windows_msvc` and `CXX_x86_64_pc_windows_msvc`: a shell script that creates an
  empty file at the path after `-o` (or in a `-Fo<path>` argument) and exits 0.
- `AR_x86_64_pc_windows_msvc`: a script turning `-out:X objs…` into `/usr/bin/ar rcs X objs…`.
- `RC_x86_64_pc_windows_msvc`: a script named `llvm-rc` that, when any argument is `/?`, prints
  `OVERVIEW: LLVM Resource Converter`, and otherwise creates the file named by `/fo`.

With those exported, `cargo clippy -p fe-workbench -p fastedit --all-targets --target
x86_64-pc-windows-msvc -- -D warnings` must pass. Quote the passing lines into the criteria
evidence. The lead pushes the lane head to a `ci/` draft PR for real Windows CI evidence.

## Implementation notes

- Both `cfg(any(unix, test))` gates are in (ad05284b6). No new components or strings.
- Follow-up (the lead is filing it): Windows cross-clippy `--all-targets` debt outside this card's
  scope, all under `crates/`. Listed from a run without `-D warnings`; the fe-workbench lib test
  target stops at its errors, so more may show once they are fixed.
  - Errors: `fe-workbench/src/tests/remote_trust.rs:34` (E0432 `crate::notebook_tests`);
    `fe-workbench/src/lane_buffers_tests.rs:763`, `:872` (E0433 `os::unix`).
  - `fe-terminal/src/session.rs:593`, `fe-terminal/src/shell.rs:1162` (dead code).
  - `fe-workbench/src/debug_session.rs:1820` (unused `cx`), `project_panel.rs:658`,
    `workbench_root.rs:103` (dead code).
  - `fe-workbench/src/remote_ports.rs:44`, `:47`, `:52`, `:60`, `:80`, `:88`, `:98`, `:195`, `:234`,
    `:550`, `:562` (dead code).
  - `fe-workbench/src/remote_window.rs:463`, `:1393`, `:1418`, `:1450` (dead code).
  - `fastedit/src/velopack_update.rs:310` (variant never constructed).
  - Unused imports: `fe-workbench/src/tests/compare_folders.rs:11`, `:18`; `debug_attach.rs:10`,
    `:15`, `:20`; `github_auth.rs:10`, `:15`, `:21` (all in `fe-workbench/src/tests/`).
