---
task_uid: "01m98z6bjxvwj7gby41yyvbs88"
task: "T855"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "crates/fe-config/tests/underline_reassigned_setting.rs: editor.underline_reassigned defaults to true and is in settings.schema.json and settings-template.toml"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/tests/reassigned_underline_setting.rs: false clears the tree-sitter underlines in an open .ts buffer, true brings them back, and the rust-analyzer mutable underline test still passes"
    required: true
    manual: false
  - id: "C3"
    text: "cargo test -p fe-config l10n (settings and template ftl, qps-ploc fixture) passes with the new key"
    required: true
    manual: false
---

# Setting editor.underline_reassigned turns off the tree-sitter reassigned-variable underline (Mac T2201)

Follow-up to the tree-sitter reassigned-variable underline card (TypeScript/JavaScript and Python), which draws the marks always on. Add the off switch: `editor.underline_reassigned` (bool, default true) in crates/fe-config/src/settings.rs next to bracket_pair_colors, with its doc comment, crates/fe-config/settings.schema.json, settings-template.toml, l10n/en-US/settings.ftl and settings-template.ftl, the qps-ploc fixture the l10n tests force, and crates/fe-workbench/l10n/en-US/settings.ftl. Off removes the tree-sitter marks only; rust-analyzer's `mutable` underline (lsp_semantic_tokens.rs modifier_marks) is unaffected. Model on editor.bracket_pair_colors (settings.rs ~1117/1524).

## Implementation notes

- A workbench only learns its window's settings at construction and in `reload_settings`, so the scope was widened to `workbench.rs`, `workbench_root.rs` and the generated `docs/user/src/reference/settings.md`.
- Reused `reassigned_underline`'s existing off path in `adopt` (the `enabled` gate); the per-window value is a `Global` set of the workbenches turned off.
- The new workbench test reuses the helpers of `tests/reassigned_underline.rs`.
