---
task_uid: "01m7whze357xw2xkw9an79aqxv"
task: "T391"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "The What's New tab's heading reads `\u003capp\u003e \u003cversion\u003e` as today for a stable build and `\u003capp\u003e \u003cversion\u003e (preview)` when the running version has a `-preview.N` suffix (the label comes from the running version, not from the setting, so it is right after the user flips the setting but before updating)."
    required: true
    manual: false
  - id: "C2"
    text: "Notes lookup accepts a running `X.Y.Z-preview.N`: it shows release-notes/\u003cversion\u003e.md files up to and including the running version by `ReleaseVersion` order; a missing file for a preview build shows the stable-to-be's cumulative notes if present, else the existing 'no notes' state. Tests in crates/fe-workbench/tests/channel_label.rs: `stable_heading_has_no_channel_label`, `preview_heading_is_labelled`, `preview_shows_notes_up_to_itself`, `a_stable_notes_file_above_the_running_preview_is_left_out`."
    required: true
    manual: false
  - id: "C3"
    text: "The About panel is the OS one and reads CFBundleShortVersionString (CH4 makes it `X.Y.Z-preview.N` on preview builds); this card does not change it. Say in the finish note if Linux or Windows has an About that needs the label too."
    required: true
    manual: false
---

# What's New and the Settings page show the running channel (channels 3) (Mac T1995)

# Show the channel in What's New

Read crates/fe-workbench/src/whats_new.rs (heading, the up-to-running filter) and crates/fe-config/src/whats_new.rs (parse_version, to be paired with CH1's ReleaseVersion). release-notes/ has one file per stable version today; a preview may reuse the next stable's draft file name (`release-notes/0.3.0-preview.2.md` is allowed by CH4).


Read the files named before starting. Do not widen --scope; if a file outside it is needed, stop and respec. New tests go in new files.
