---
task_uid: "01m8vprychvpp5x68qzyymra20"
task: "T512"
rev: 1
type: "bugfix"
complexity: "xs"
criteria:
  - id: "C1"
    text: "A project settings file's update table changes nothing, and a warning names each key it set"
    required: true
    manual: false
  - id: "C2"
    text: "The user's settings file still turns automatic checks off"
    required: true
    manual: false
---

# An untrusted launch folder's settings can switch off automatic update checks: the whole update table is user-only (security review 2 W2)

Security review 2 (2026-12-01), finding W2. Low.

## The defect

A project settings file can't set `update.channel`, but the filter drops only that key: "its other `update` keys stay" (`drop_update_channel`, `crates/fe-config/src/settings.rs:3217-3223`). The launch folder's project file is merged before trust is known (`crates/fastedit/src/main.rs:141-143`) and `settings.update.automatic_checks` is read from the merged settings to start the updater (`main.rs:1074-1081`). So a folder that ships `.tenmoku/settings.toml` with `[update] automatic_checks = false`, opened as the launch folder, trusted or not, starts Sparkle in manual mode and turns the grammar index refresh off: that session silently stops looking for security updates.

## The fix

The whole `update` table is user-only: a project layer's `update` table is dropped with one warning naming each key it set (keep `PROJECT_UPDATE_CHANNEL`'s wording for `channel`; add one for the table), as `drop_chat` and `drop_remote` do theirs. Update the settings docs and schema note for `update.*`.

## Tests

Regression test, new file `crates/fe-config/tests/project_update_keys.rs`, in the style of `tests/update_channel_setting.rs`: `a_project_file_cannot_turn_off_automatic_update_checks`. A project file `[update]\nautomatic_checks = false\n` loaded with `SettingsStore::load(None, Some(project))`; `assert!(store.settings().update.automatic_checks)` first, then that a warning diagnostic names the key. A second test: the user file still turns it off.
