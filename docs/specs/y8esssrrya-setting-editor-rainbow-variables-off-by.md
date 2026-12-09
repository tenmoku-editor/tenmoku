---
task_uid: "01m8htdmcskn2x1wy8esssrrya"
task: "T2207"
rev: 1
type: "feature"
complexity: "xs"
criteria:
  - id: "C1"
    text: "crates/fe-config/tests/rainbow_variables_setting.rs: editor.rainbow_variables defaults to false, parses true, and is in settings.schema.json and the template"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/tests/rainbow_variables_setting.rs: toggling the setting in a running workbench adds and removes the rainbow marks in an open .ts buffer with no restart"
    required: true
    manual: false
  - id: "C3"
    text: "cargo test -p fe-config l10n (settings and template ftl, qps-ploc fixture) passes with the new key"
    required: true
    manual: false
---

# Setting editor.rainbow_variables (off by default) turns rainbow variables on and off live

# Setting editor.rainbow_variables

Adds the boolean setting `editor.rainbow_variables`, default false, for the rainbow-variables card (which reads it). Settings only: no highlighting here.

Follow the shape of the sibling settings cards (T2201 `editor.underline_reassigned`, T2204 `editor.shade_embedded`): the field and default in crates/fe-config/src/settings.rs, the entry in settings.schema.json and settings-template.toml, the label/description keys in crates/fe-config/l10n/en-US/settings.ftl and settings-template.ftl, the qps-ploc fixture crates/fe-config/src/tests/fixtures/qps-ploc/settings-template.ftl, and the settings editor row string in crates/fe-workbench/l10n/en-US/settings.ftl. Description: "Colour each local variable and parameter by a hash of its name, so the same name is the same colour everywhere (JetBrains' semantic highlighting)."

Depends on T2204 (which itself follows T2196 and T2201) only to avoid same-file edits of the settings files; rebase on it.


Wiring: the rainbow card gates its marks through `rainbow_variables_enabled(&Workbench)` reading a workbench field that defaults to false; make that field follow `editor.rainbow_variables` live (crates/fe-workbench/src/rainbow_variables.rs), like the embedded-shading setting card (T2204).

## Implementation notes

- Regenerated `docs/user/src/reference/settings.md` (outside the listed scope; `fastedit::user_docs_fresh` requires it).
- Reused the `embedded_shading_setting` / `reassigned_underline_setting` test shape; made the `rainbow_variables` test helpers `pub(crate)` for the new test file.
