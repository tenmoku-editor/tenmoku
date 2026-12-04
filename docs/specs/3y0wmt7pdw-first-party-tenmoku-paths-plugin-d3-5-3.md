---
task_uid: "01m71t017b50fh8f3y0wmt7pdw"
task: "T1715"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "extensions/plugins/paths builds as a plugin and provides the path completion/locations described in section 5.3."
    required: true
    manual: false
  - id: "C2"
    text: "Tests in crates/fe-workbench/tests/first_party_paths.rs: `first_party_paths_completes_relative_paths`, `first_party_paths_goto_resolves_inside_root_only`, `first_party_paths_windows_style_paths_map_through_guest_paths`."
    required: true
    manual: false
---

# First-party tenmoku.paths plugin (D3, 5.3)

# First-party tenmoku.paths plugin (D3, 5.3)

Draft id D3 of the plugins stage 3 plan (docs/decisions/dqsjfernkt-plugins-stage-3.md, section 6). The design is approved by the user (2026-11-09); questions Q1 to Q7 follow the design's proposals.

Section 5.3.

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

`extensions/plugins/paths` is `tenmoku.paths`: completion with resolve (file
details), Go to Definition on a literal that names a file, and size inlay hints
with resolve. Settings `languages` and `trigger_characters`, re-registered on
`config-reloaded`. `src/paths_core.rs` has no host and is tested natively
(`tests/logic.rs`, also declared from `first_party_paths.rs`).

Choices within §5.3:

- Paths are read from the file's own folder. Drive paths (`C:\…`) are read too,
  mapped to their guest form; other absolute paths are not.
- Without `buffer.write` a completion may replace only the word before the
  caret, so an item inserts the rest of a name such as `my-file.txt`.
- **Not listed in the signed index** (no `registry.toml`):
  `scripts/build-plugin-registry.sh` archives only `extension.toml`, the wasm,
  `LICENSE*` and `README*`, so a listed plugin with a settings schema would not
  load once installed. Follow-up: archive the file `[contributes.plugin]
  settings` names, then add `registry.toml` here. Until then the plugins stage
  doesn't build this crate.

Host behaviour seen while testing, for follow-ups:

- `fs.read:workspace` preopens only trusted roots, so in an untrusted folder the
  plugin answers nothing.
- Plugins can't be asked for Go to Definition through the
  workbench's command in a headless test: its background wait runs on the thread
  the plugin's buffer request needs. `first_party_paths.rs` asks fe-lsp's
  navigation through its own manager instead.
- A request made for a version the buffer has since left answers nothing.

Reuse: the WIT worlds, `kiln_plugin::paths` (the Windows mapping in the test),
`fe_test_support::{draw, press, type_text}`. The app harness in
`first_party_paths.rs` (`serially`, `api`, `plugin_dir`, the window and plugin
install setup) copies `crates/fe-workbench/tests/first_party_blocks.rs:77-110`
and `:224-284`; a shared test support module is outside this scope and should be
a follow-up, with `LICENSE`/`build.zsh` as the two plugins have them.
