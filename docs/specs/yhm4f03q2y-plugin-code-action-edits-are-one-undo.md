---
task_uid: "01m8yrjq7ax3gwsxyhm4f03q2y"
task: "T453"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A plugin code action's edit, applied directly or accepted from its preview, is one undo step with Origin::Host(plugin id)"
    required: true
    manual: false
  - id: "C2"
    text: "A language server's code action edits apply with the same origin as before"
    required: true
    manual: false
  - id: "C3"
    text: "Plugin-scoped undo finds and reverts a plugin action's edit"
    required: true
    manual: false
---

# Plugin code-action edits are one undo step under the plugin's origin, not Origin::User (T1711 review F7) (Mac T2350)

Follow-up from T1711's review, round 2, finding F7 (medium). The T1711 worker and the lead moved it out so T1711 could land.

When a plugin's code action or resolved action edits files, fe-lsp converts those edits to ordinary `FileEdits` (`crates/fe-lsp/src/code_action.rs` ~752) and drops the plugin's identity. The workbench then applies every `FileEdits` as `Origin::User` (`crates/fe-workbench/src/workspace_edit.rs` ~247). Plugins stage 3 design §4.1 says a plugin's edit is one undo step under the plugin's origin, and plugin-scoped undo can't find these edits.

Fix: carry the originating plugin identity on fe-lsp's `FileEdits` (`crates/fe-lsp/src/workspace_edit.rs`) through action application and preview acceptance. Apply the transaction with `Origin::Host(plugin_id)`; a server's edits keep their current origin. New tests go in a new file, `crates/fe-workbench/src/tests/plugin_edit_origin.rs`, declared from `src/tests/mod.rs`.

## Implementation notes

- `FileEdits` gained `plugin: Option<Arc<str>>`; `code_action::external()` stamps it with the source's `name()` (the plugin id for `PluginSource`). The workbench's `apply_file_edits_as` applies each run of text edits under `Origin::Host(plugin)`, else `Origin::User`; a run never mixes plugins. Previews clone `FileEdits`, so acceptance keeps the field.
- Reused: `FileEdits::closed` pattern (added test-support `FileEdits::open` and `by_plugin` beside it), `RefactorPreview::selected`, `Lsp` test harness.
- Preview acceptance is tested at `RefactorPreview::selected` plus apply, not through the full AI-changes panel.
