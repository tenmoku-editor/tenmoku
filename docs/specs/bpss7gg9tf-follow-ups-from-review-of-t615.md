---
task_uid: "01m8ffccr8mz3sbkbpss7gg9tf"
task: "T764"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T615

Findings of the review of T615 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-config/src/agent_settings.rs:42: The reserved project_permissions key still appears as editable user settings. SettingsModel generates rows from its schema and reads the unfiltered user table, so selecting a restriction writes a value the store drops, while the editor displays it as effective. This violates the explicit requirement to keep this key out of user rows and can mislead users about active restrictions.
  fix: Exclude agents.project_permissions from editable settings rows and ensure the model ignores file-supplied values when calculating effective settings. Add regression coverage using a user-supplied reserved key and assert that no editable rows expose it.
  instances: crates/fe-config/src/agent_settings.rs:42, crates/fe-config/src/settings_model.rs:418

## Implementation notes

- F2: the public `settings_schema()` leaves out `agents.project_permissions`
  (`hide_project_permissions`, agent_settings.rs), so `SettingsModel` has no row or
  group for it and nothing reads a file's value. The store still checks files
  against the whole schema, which a project's narrowed table needs. An empty
  `project_permissions` is no longer serialized, so the defaults don't list it.
- Reused: `settings_schema()` as the one list of settings, the existing goldens
  (`schema_matches_golden` rewrites the schema and `settings.ftl`) and
  `tests/agent_settings.rs`. The eight `workbench-settings-label-*` messages for
  the rows are removed.
- `docs/user/src/reference/settings.md` is generated from `settings_schema()`, so it
  must drop its `agents.project_permissions` section
  (`cargo run -p fastedit --example gen_user_docs`, which
  `crates/fastedit/tests/user_docs_fresh.rs` checks). It is outside this task's
  scope; T698 released it, so the respec added it and the section is removed.
- Follow-up: `applied_agents` (crates/fe-config/src/settings_model.rs:748) now
  builds a `project_permissions` table that no row reads, so it can be deleted and
  `applied_project` can drop `agents` whole. T698 claims that file.
