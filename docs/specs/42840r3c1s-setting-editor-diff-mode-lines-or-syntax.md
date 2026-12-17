---
task_uid: "01m9wxznscn1ct5j42840r3c1s"
task: "T923"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-config test lines_by_default_and_a_settings_file_picks_syntax passes; an unknown diff_mode value is a diagnostic"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test new_views_open_in_the_set_mode passes: with diff_mode syntax in the restore style a new DiffView is in Syntax; toggling one view leaves another and the setting alone"
    required: true
    manual: false
  - id: "C3"
    text: "docs/user/src/reference/settings.md and settings.schema.json have editor.diff_mode; cargo nextest run -p fe-config -p fe-gpui passes"
    required: true
    manual: false
---

# Setting editor.diff_mode (lines or syntax, lines by default) picks the mode new diff views open in (Mac T2429)

# Setting editor.diff_mode: diff views open in Lines or Syntax

Part 7 of the syntax-aware diff (design-structural-diff.md). sd-06 gives each
diff view a Lines | Syntax switch, starting in Lines. This card adds the setting
that picks the mode new diff views open in, `editor.diff_mode = "lines" |
"syntax"`, default `"lines"` (see the design's decision 1). The header switch
still changes only its own view; changing the setting doesn't flip views
already open.

## What to build

- `crates/fe-config/src/settings.rs`: `pub enum DiffMode { Lines, Syntax }`
  (`#[serde(rename_all = "snake_case")]`, `JsonSchema`, `Default = Lines`) and
  `EditorSettings::diff_mode: DiffMode`, documented "How diff views compare a
  file's versions when they open: `lines` by row and word, `syntax` by the
  language's syntax tree, highlighting only tokens that changed. Each view's
  header switches its own."
- `settings-template.toml`, `settings.schema.json`, the two `.ftl` files and the
  qps-ploc fixture, `docs/user/src/reference/settings.md`, as the precedent did.
- `crates/fe-gpui/src/diff_view.rs`: `DiffView::new` reads `diff_mode` from the
  `restore_style(cx)` settings it already reads and starts in Syntax when set
  (`set_syntax(true, cx)` from sd-06).
- `crates/fe-workbench/l10n/en-US/settings.ftl`: the settings editor's label.

## Files

- `crates/fe-config/src/settings.rs`, `crates/fe-config/settings-template.toml`,
  `crates/fe-config/settings.schema.json`
- `crates/fe-config/l10n/en-US/settings.ftl`, `crates/fe-config/l10n/en-US/settings-template.ftl`,
  `crates/fe-config/tests/fixtures/qps-ploc/settings-template.ftl`
- `crates/fe-config/tests/diff_mode_setting.rs` (new)
- `crates/fe-workbench/l10n/en-US/settings.ftl`
- `crates/fe-gpui/src/diff_view.rs`, `crates/fe-gpui/src/diff_view_syntax_setting_tests.rs` (new)
- `docs/user/src/reference/settings.md`

## Precedent

T2204 (5451d0e4d), `editor.shade_embedded`: the same set of fe-config files, a
`tests/<name>_setting.rs`, the settings reference row.

## Reuse

`restore_style` (`crates/fe-gpui/src/pane_item.rs:2086`), which `DiffView::new`
already calls; no new global.

## Tests

- `crates/fe-config/tests/diff_mode_setting.rs`:
  `lines_by_default_and_a_settings_file_picks_syntax` (as
  `shade_embedded_setting.rs`), and an unknown value is a diagnostic.
- `crates/fe-gpui/src/diff_view_syntax_setting_tests.rs`:
  `new_views_open_in_the_set_mode`: with `set_restore_style` given
  `diff_mode: Syntax`, a new `DiffView` is `is_syntax()`; with the default it
  isn't; toggling one view leaves the setting and a second view alone.

`cargo nextest run -p fe-config -p fe-gpui` passes.

## Implementation notes

- Reused `restore_style` (no new global), sd-06's `DiffView::set_syntax`, and
  the `shade_embedded` settings pattern. `DiffView::new` calls `set_syntax`
  after its first `sync_buffers`, so a line diff in flight starts the syntax
  diff when it lands.
- Scope was respecced for two files the spec missed or misnamed: the qps-ploc
  fixture is under `crates/fe-config/src/tests/fixtures/`, and `DiffMode` is
  re-exported from `crates/fe-config/src/lib.rs`.
