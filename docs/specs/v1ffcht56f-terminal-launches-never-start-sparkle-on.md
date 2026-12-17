---
task_uid: "01ma0rqca4sz96b3v1ffcht56f"
task: "T2548"
rev: 5
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "A terminal launch through a symlink to the bundle's executable respawns its detached server from the canonical path inside the .app: the new regression test (crates/fastedit/tests/detached_server_exe.rs or a new src test file) passes and fails at base"
    required: true
    manual: false
  - id: "C2"
    text: "sparkle::start logs one warn line naming the reason when a bundled build (Sparkle.framework present) decides Policy::Off for a reason other than perf, wait or test; sparkle_tests pass"
    required: true
    manual: false
  - id: "C3"
    text: "Manual check recorded in Implementation notes: a signed scratch bundle launched as tenmoku \u003cpath\u003e through a terminal symlink logs 'Sparkle checks the … feed' after its 'kind detached' launch line. The installed /Applications check is the person's action card T2551."
    required: true
    manual: false
---

# Terminal launches never start Sparkle on macOS: the detached server respawns through the tenmoku symlink, so Check for Updates… falls back to the GitHub download toast

USER report (12-16): "often when checking for updates on Mac, it shows the toast to download from Git instead of the auto updater."

## Evidence

~/Library/Logs/Tenmoku/tenmoku.log: every `launch: … kind LaunchServices` line (Finder, Dock, `open`) is followed by `Sparkle checks the preview feed: …`. Every `kind detached` line (a terminal launch: `tenmoku <path>` through the `~/.local/bin/tenmoku -> /Applications/Tenmoku.app/Contents/MacOS/tenmoku` symlink, respawned by `ipc::detach`) has no Sparkle line and no "will ask GitHub" warning. So in a terminal-launched app `sparkle::start` decides `Policy::Off` silently, no `UpdaterHook` is set, and Check for Updates… falls through to the GitHub toast (`update_check::run`).

Likely cause (verify first): `ipc::detach` respawns `std::env::current_exe()`, which on macOS can be the symlink path the user ran (`~/.local/bin/tenmoku`). `sparkle::start` canonicalizes the exe before `framework_path`, so the framework is found, but `platform::has_feed_keys` reads `NSBundle::mainBundle()`, which for an exe run through a path outside the .app is not Tenmoku.app, so SUFeedURL/SUPublicEDKey are missing and the policy is Off. Sparkle's SPUStandardUpdaterController also takes mainBundle as its host bundle, so the respawned server must itself run from the real path inside the .app.

## Fix

- `ipc::detach` respawns the canonical executable (the real path inside the .app), so the server's mainBundle is Tenmoku.app. Keep `detached_command`'s shape.
- If the root cause turns out different (e.g. `wait_launch` set for plain terminal launches), fix that instead and say so in Implementation notes.
- When `sparkle::start` decides `Policy::Off` in a bundled build (framework present) for a reason other than perf/wait/test, log one warn line saying why (no feed keys in the main bundle), so this can't be silent again.

## Tests

Regression tests go in new files and use only APIs that exist at base (the regression stage overlays tests/** onto base): e.g. a crates/fastedit/tests/ test that runs the real detach path's command builder against a temp symlink to a fake `X.app/Contents/MacOS/x`, or a `#[cfg(test)]` hook read from a test-support module (T2302 r4 pattern). It must fail at base.

## Implementation notes

- Root cause confirmed as specced: `ipc::detach` respawned `current_exe()`, which on macOS is the path as run (the symlink). It now canonicalizes first. Regression test `tests/detached_server_exe.rs` runs a copy of the test binary at `X.app/Contents/MacOS/x` through a symlink; it fails at base (ran as the symlink) and passes now.
- `sparkle::start` warns once when a bundled build has no feed keys and isn't perf/wait/test (`feed_keys_missing`, tested inline in sparkle.rs, because the regression stage overlays sparkle_tests.rs onto base).
- C3: run on 12-17 with a local bundle, not the installed app: `scripts/bundle-macos.sh --binary <debug tenmoku> --sparkle --feed-url https://example.invalid/appcast.xml --ed-public-key <random>`, CFBundleIdentifier set to `dev.t2548.smoke` and the preview feed to example.invalid, re-signed with `--sign-only` (ad-hoc, not Developer ID). Launched as `<scratch>/bin/tenmoku <dir>`, a symlink to the bundle's executable, under `script -q /dev/null` for a terminal, with scratch HOME, TMPDIR and TENMOKU_STATE_DIR and no running instance on that socket. The server ran from `…/out/Tenmoku.app/Contents/MacOS/tenmoku` and logged:

  ```
  [INFO tenmoku] launch: version 0.4.0-preview.8 pid 74999 kind detached displays 0
  [INFO fastedit] Sparkle checks the preview feed: https://example.invalid/appcast-preview.xml
  ```

  Not covered: a Developer ID signed build in /Applications (the action card T2551), and clicking Check for Updates… (the feed is unreachable). After release: `tenmoku <path>`, then `rg 'kind detached|Sparkle checks' ~/Library/Logs/Tenmoku/tenmoku.log`.
- T2321 F9 (ipc.rs:1114) not fixed: the shared predicate is `Workbench::is_remote` (fe-workbench/src/workbench_chrome.rs:930), `pub(crate)` and outside this scope. Needs a follow-up making it `pub` and using it in `document_window`, plus the set_root regression.
