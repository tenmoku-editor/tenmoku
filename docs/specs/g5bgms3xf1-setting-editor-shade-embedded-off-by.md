---
task_uid: "01m8hsr7w29fa983g5bgms3xf1"
task: "T2204"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Settings::default().editor.shade_embedded is false; [editor] shade_embedded = true parses (crates/fe-config/tests/shade_embedded_setting.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "settings.schema.json, settings-template.toml, settings.ftl, settings-template.ftl, the qps-ploc fixture and the workbench settings.ftl label all carry the key, and the existing l10n and schema tests pass"
    required: true
    manual: false
  - id: "C3"
    text: "Toggling the setting in a running workbench shades and unshades an open file with an embedded-language region with no restart, and a window that starts with the setting on shades from its first draw (crates/fe-workbench/src/tests/embedded_shading_setting.rs). The test may use a Markdown fence, as the shading precedent crates/fe-workbench/src/tests/embedded_shading.rs does: the .http grammar is a wasm extension the gate does not build, so an .http test would not run there."
    required: true
    manual: false
---

# Setting editor.shade_embedded (off by default) turns the embedded-language shading on and off live

# Setting editor.shade_embedded (off by default) switches the embedded-language shading on

The shading from the previous card is gated by `embedded_shading_enabled`; this card adds the setting that drives it. Model on `editor.bracket_pair_colors` (settings.rs:1245, default at :1654; schema :610 and :2473; template line 119; ftl in crates/fe-config/l10n/en-US/settings.ftl:213 and settings-template.ftl:116; qps-ploc fixture crates/fe-config/src/tests/fixtures/qps-ploc/settings-template.ftl; label in crates/fe-workbench/l10n/en-US/settings.ftl:105). Default false. Changing it in settings or the settings editor turns the shading on/off live in open editors with no restart (see crates/fe-workbench/src/settings_editor_tests.rs:666 for how a key is exercised). Test in new file crates/fe-config/tests/shade_embedded_setting.rs and a workbench test in new file crates/fe-workbench/src/tests/embedded_shading_setting.rs.
Depends on T2196 and T2201 only to avoid same-file edits of the settings files; rebase on both.

## Implementation notes

- Modelled on `editor.bracket_pair_colors`; live reload is `Workbench::reload_embedded_shading`, called from `reload_settings` (workbench_root.rs).
- Golden files (`settings.schema.json`, `settings-template.ftl`) regenerated with `UPDATE_GOLDEN=1`.
- Regenerated `docs/user/src/reference/settings.md` with `cargo run -p fastedit --example gen_user_docs` (outside the listed scope): `user_docs_fresh` fails the gate without it.
- The workbench test reuses `settle`, `workbench`, `open`, `write` and `marks` from `tests/embedded_shading.rs` (outside the listed scope): their visibility is widened to `pub(super)`, nothing else changed there.
- Startup: `EmbeddedShading::new(&settings)` starts a window with `editor.shade_embedded` already on (as `Todos::new` does), since `give()` skips `reload_settings` when settings equal the current ones; `a_window_starting_with_the_setting_on_shades` pins it.
- The live-toggle test uses a Markdown fence rather than an `.http` file: the http grammar is an extension wasm module that only `scripts/build-grammar-wasm.sh` builds, so an `.http` test would be ignored in the gate (as the islands2 tests are). Both are the same embedded-region path (`tests/embedded_shading.rs:122`).
