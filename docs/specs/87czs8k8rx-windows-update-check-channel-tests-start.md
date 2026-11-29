---
task_uid: "01m8jxt1pex6my7q87czs8k8rx"
task: "T781"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "window() leaves no user settings path on any platform (ConfigDirOverride(None) or USERPROFILE removed), so no ConfigWatcher (config-watcher thread) starts for the user's LSP settings layer"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test passes preview_channel_offers_a_newer_preview and draft_and_malformed_tags_are_skipped_on_both_channels on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only"
    required: true
    manual: false
---

# Windows: update_check_channel tests start a real config-watcher on %USERPROFILE%'s settings (HOME removed, USERPROFILE kept) (Mac T2232)

# Windows: update_check_channel tests start a real config-watcher on %USERPROFILE%'s settings (HOME removed, USERPROFILE kept) (Mac T2232)

`fe-workbench::update_check_channel preview_channel_offers_a_newer_preview` and `draft_and_malformed_tags_are_skipped_on_both_channels` (crates/fe-workbench/tests/update_check_channel.rs) fail on GH CI windows Test (pr15 run, 2026-11-29, run 46221908285).

Cause: `user_layer` skips its real `fe_config::ConfigWatcher` only under `cfg!(test)` (crates/fe-workbench/src/lsp.rs:215), which is false in an integration test: tests/*.rs link the fe-workbench lib built without `cfg(test)`. `settings_path`'s `#[cfg(test)] return None` (crates/fe-workbench/src/open.rs:525) doesn't apply either. `window()` removes `TENMOKU_CONFIG_DIR`, `XDG_CONFIG_HOME` and `HOME`, which leaves no config directory on Linux and macOS. On Windows, though, `kiln_core::AppPaths::resolve` falls back to `USERPROFILE` for the home (kiln/crates/kiln-core/src/paths.rs:146). So `settings_path` gives `%USERPROFILE%\.config\tenmoku\settings.toml`, and `lsp::user_layer` (lsp.rs:201) reads that file and starts a ConfigWatcher on it: a `config-watcher` thread inside a gpui test, on the user's real settings. That thread is what T596 (Mac T1762) removed from the shared test harness, because gpui's test scheduler fails on its activity on Windows.

Fix (test only, crates/fe-workbench/tests/update_check_channel.rs): have `window()` set `fe_workbench::ConfigDirOverride(None)` (exported at crates/fe-workbench/src/lib.rs:197) as a global before it opens the window. Then `settings_path` is None on every platform, as it already is on Linux and macOS here, and no user LSP layer or watcher is made. The test's own `ConfigService` and user settings file, which carry `update.channel`, are unchanged. Removing `USERPROFILE` along with the other variables also works, but the override doesn't depend on which variables a platform reads. Product code is unchanged.

## Tests

- GH CI windows Test passes `preview_channel_offers_a_newer_preview` and `draft_and_malformed_tags_are_skipped_on_both_channels`, run on a ci/T<n>-windows draft PR (manual). All five tests in the file still pass on the gate.
- Criteria-file names: `preview_channel_offers_a_newer_preview`, `draft_and_malformed_tags_are_skipped_on_both_channels` (bare, unique; or `fe-workbench::update_check_channel.<name>`).

## Helium reconstruction (lead, 11-29)

The visible words are the Mac's. Helium completed the end of the title after "USERP…", C1's tail, C2's tail, the run date, the rest of the Cause after "in an integrati…", the rest of the Fix after "`fe_workbench::ConfigDirOverr…", and the Tests section. Checked at helium main 80ceac79c: `cfg!(test)` is false in tests/*.rs, window() removes HOME but not USERPROFILE, and AppPaths falls back to USERPROFILE on Windows, as the cause says. That the failure is the gpui scheduler's thread check is helium's reading, from T596. The brief doesn't give the panic.

## Implementation notes

- `window()` sets the existing `fe_workbench::ConfigDirOverride(None)`
  (crates/fe-workbench/src/open.rs:512), as crates/fastedit/tests/reopen_last_session.rs:30
  and close_folder_reopen.rs:30 do. The variables it already removed stay
  removed: in an integration test the override covers the settings path, but
  `keymap_path` (src/shortcuts_editor.rs:1744) and `user_snippets_dir`
  (src/user_snippets.rs:51) honour it only under `cfg(test)`.
- Windows CI (run 46286016046, branch ci/t2232-windows at b0aea9268, this
  test file byte for byte, on mac/main 5709659ce): all five tests in the file
  pass, with no `Detected activity on thread` panic in the job. Its 16
  failures and 1 timeout are in other tests. Sibling runs on the same base
  without the change fail tests of this file with that panic on the
  `config-watcher` thread (46286011737, 46286012078, 46286013255,
  46286017186), which confirms the cause.
- Follow-up candidate, outside this scope: extension_install_dialog.rs fails
  with the same panic in run 46286017186
  (`a_namespace_registered_while_the_dialog_is_open_is_reserved`). These
  files in crates/fe-workbench/tests also leave `USERPROFILE` set and set no
  override: a11y_announce.rs:38, a11y_announcer.rs:16, a11y_landmarks.rs:21,
  a11y_pickers.rs:38, a11y_tabs_tree.rs:25, a11y_tree_dump.rs:25 (these six
  also remove `FASTEDIT_CONFIG_DIR`, not `TENMOKU_CONFIG_DIR`),
  extension_install_dialog.rs:27 and first_party_blocks.rs:85. Many other
  files there repeat a longer list that includes `USERPROFILE`; one shared
  test helper could hold it.
