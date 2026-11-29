---
task_uid: "01m8d5jt79t9w9nm1vgc680xv6"
task: "T2171"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "PluginEntry has an optional description; an index without it still parses and verifies (test in crates/fe-registry/tests/plugin_index.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/build-plugin-registry.sh writes each plugin's description from its manifest only when PLUGIN_INDEX_DESCRIPTIONS=1, and by default writes none, so the published index still parses in v0.3.0 (whose PluginEntry denies unknown fields); both cases covered by scripts/test-build-plugin-registry.sh, and docs/release/plugin-registry.md says when to turn it on"
    required: true
    manual: false
  - id: "C3"
    text: "The Extensions list shows a plugin's description under its name (fe-workbench test), and Blocks' entry reads as a falling-blocks game started with Blocks: Play"
    required: true
    manual: false
---

# Plugin descriptions: an optional description in the signed index's plugin entries, written by build-plugin-registry.sh and shown in the Extensions list (T2009 F2)

# Plugin descriptions in the signed index and the Extensions list

Found by T2009's review (F2). The Blocks plugin should be described in its registry entry and in the Extensions list as "a falling-blocks game started with `Blocks: Play`". Nothing carries a description today:

- `fe_registry::plugins::PluginEntry` (`crates/fe-registry/src/plugins.rs`) has `deny_unknown_fields` and no `description` field.
- `scripts/build-plugin-registry.sh` writes none.
- The fe-workbench Extensions list shows none for a plugin.

Add an optional `description` to `PluginEntry`. Older indexes without it must still parse, and the signature scheme is unchanged. `build-plugin-registry.sh` takes it from the plugin's `extension.toml` (or its `registry.toml`, whichever the manifest format already uses for a summary), and the Extensions list shows it under the plugin's name, with its strings through l10n. Cover it in `crates/fe-registry/tests/plugin_index.rs`, `scripts/test-build-plugin-registry.sh` and an Extensions-list test, and update `docs/release/plugin-registry.md`. Fill in the Blocks plugin's description if T2009 has landed without one.

This depends on T2170 (CI wiring), which edits the same plugin-registry doc and test script.

## Implementation notes

- Reused: `kiln::core::Manifest::description`, which kiln already parses from
  `extension.toml`, so the app and `build-plugin-registry.sh` read one field;
  `update_check::one_line`, now `pub(crate)`, for the row's one line; gpui's
  `truncate()` keeps the row's second line to one line; the picker tests' host
  setup, split into `start` so a test can bring its own extensions.
- The 24 px row (`kiln_ui::ROW_HEIGHT`) has no room for a third line, so the
  description leads the line under the name; Enter's details have it in full.
- Blocks' `extension.toml` already had the description T2009 gave it ("A
  falling-blocks game in a panel. Start it with Blocks: Play."), so it is
  unchanged; the fe-workbench test reads that manifest.
- Compatibility: the `PluginEntry` of v0.3.0 and v0.3.1-preview.1 denies
  unknown keys, so each refuses an index in which any plugin has a
  `description`. The script writes none unless `PLUGIN_INDEX_DESCRIPTIONS=1`
  (rev 2). Until then the published index has no descriptions; the Extensions
  list reads the installed manifest, so it shows them regardless.
