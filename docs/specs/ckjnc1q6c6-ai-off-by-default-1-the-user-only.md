---
task_uid: "01ma5rn66td4xt16ckjnc1q6c6"
task: "T561"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "Settings has an [experimental] table with ai: Option\u003cbool\u003e, unset by default and listed in the template: ai_is_unset_by_default_and_the_template_lists_it"
    required: true
    manual: false
  - id: "C2"
    text: "Unset, ai is on in a debug build and off in a release build, checked both ways in one binary through ExperimentalSettings::ai_enabled_in: unset_ai_is_on_in_debug_builds_and_off_in_release, a_set_ai_wins_in_either_build"
    required: true
    manual: false
  - id: "C3"
    text: "A project file's [experimental] is dropped with a PROJECT_EXPERIMENTAL warning, and SettingsModel says a project may not set it: a_project_file_cant_set_experimental_ai, tests::l10n::project_warnings_are_their_constants_in_en_us"
    required: true
    manual: false
  - id: "C4"
    text: "Schema golden, template l10n and generated settings reference are current: tests::settings::schema_matches_golden, tests::l10n::template_ftl_matches_golden, every_schema_leaf_has_one_row, reference_pages_are_up_to_date, generated_pages_cover_every_setting_key"
    required: true
    manual: false
---

# AI off by default 1: the user-only [experimental] ai setting, unset = on in debug builds and off in release (ai_enabled_in seam); a project file can't set it (Mac T2600)

# AI off by default 1: the `[experimental] ai` setting, user-only, defaulting per build

## Problem

Release builds should ship with the AI features hidden until the user opts
in. There is no setting to opt in with, and no `[experimental]` table:
`Settings` (crates/fe-config/src/settings.rs:35-98) has `chat` (:68) and
`agents` (:71) but nothing that says whether AI is offered at all. The
setting has to be the user's alone, as `[chat]` is: a cloned repo must not
turn AI on (or off) for whoever opens it.

## Change

- **The table.** Add `pub experimental: ExperimentalSettings` to `Settings`
  (crates/fe-config/src/settings.rs:35), `#[serde(default)]`, with one key,
  `ai: Option<bool>`, unset by default, `skip_serializing_if` none, as
  `lsp.servers.<name>.add_on` is (settings.rs:2118). Its doc comment says:
  unset, AI features are on in development builds and off in releases; it
  applies at the next launch.
- **The default seam.** `ExperimentalSettings::ai_enabled_in(&self,
  debug_build: bool) -> bool` is `self.ai.unwrap_or(debug_build)`;
  `ai_enabled(&self)` calls it with `cfg!(debug_assertions)`. Nothing else
  reads `cfg!(debug_assertions)` for this, so one test binary checks both
  builds through `ai_enabled_in`.
- **User-only**, as `[clipboard]` was made in 5fd8f5d12 (T896) and `[chat]`
  is: a `PROJECT_EXPERIMENTAL` warning constant beside `PROJECT_CLIPBOARD`
  (settings.rs:3479) with its `config-project-experimental-ignored` key
  (crates/fe-config/l10n/en-US/config.ftl, `project_warning` at
  settings.rs:2763, the l10n pin in crates/fe-config/src/tests/l10n.rs:280);
  `drop_experimental` = `drop_table(layer, "experimental", …)` (as
  `drop_clipboard`, settings.rs:3483) registered with
  `.project_filter(ProjectFilter::new("experimental", drop_experimental))`
  in `options_for` (settings.rs:2518); `["experimental", ..]` in
  `SettingsModel::workspace_allowed` (crates/fe-config/src/settings_model.rs:265)
  and `table.remove("experimental")` in `applied_project` (settings_model.rs:426).
- **Schema, template, labels, docs.** `settings.schema.json` (the golden),
  `settings-template.toml` with a commented `# ai =` line and its
  `settings-template.ftl` block (plus the qps-ploc fixture,
  crates/fe-config/src/tests/fixtures/qps-ploc/settings-template.ftl), the
  description in crates/fe-config/l10n/en-US/settings.ftl, the Settings tab's
  label `workbench-settings-label-experimental-ai` in
  crates/fe-workbench/l10n/en-US/settings.ftl, and
  docs/user/src/reference/settings.md regenerated with
  `cargo run -p fastedit --example gen_user_docs`.

Nothing reads the setting yet; the next card does.

## Tests

New file crates/fe-config/tests/experimental_ai_setting.rs, after
crates/fe-config/tests/clipboard_settings.rs:

- `ai_is_unset_by_default_and_the_template_lists_it`: `Settings::default()
  .experimental.ai` is `None`; the template loads with no diagnostics and
  contains `[experimental]` and `# ai`.
- `unset_ai_is_on_in_debug_builds_and_off_in_release`:
  `ai_enabled_in(true)` and `ai_enabled_in(false)` on the default.
- `a_set_ai_wins_in_either_build`: `ai = false` and `ai = true` from a
  user file, each checked with `ai_enabled_in(true)` and `(false)`.
- `a_project_file_cant_set_experimental_ai`: a project file with
  `[experimental] ai = true` over a user file with `ai = false` leaves it
  false, with one warning reading `PROJECT_EXPERIMENTAL`; and
  `SettingsModel` reports the entry as not `workspace_allowed`, its effective
  value the user's.

Existing tests that must pass: `tests::settings::schema_matches_golden`,
`tests::l10n::project_warnings_are_their_constants_in_en_us`,
`tests::l10n::template_ftl_matches_golden`, `every_schema_leaf_has_one_row`
(fe-config), and fastedit's `reference_pages_are_up_to_date` and
`generated_pages_cover_every_setting_key`.
