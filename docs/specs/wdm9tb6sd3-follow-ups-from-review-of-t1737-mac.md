---
task_uid: "01m8pjng6qpgcwwawdm9tb6sd3"
task: "T494"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1737 (Mac T2179)

Findings of the review of T1737 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-lsp/src/navigation.rs:367: References and their companion definitions now use separate admissions, replacing the atomic document_request_pair. An edit between admissions can admit references but reject definitions; changes to another open document can also give the requests different snapshots. The definition admission is discarded, so its locations are subsequently decoded against the reference admission, potentially marking the wrong reference as a definition.
  fix: Restore paired admission per server, retaining capability gates and independent timeouts. Add a regression covering edits between request admissions.
  instances: crates/fe-lsp/src/navigation.rs:353, crates/fe-lsp/src/navigation.rs:367

- F2 medium crates/fe-lsp/src/code_action.rs:199: The fan-out sends the same diagnostics, including opaque Diagnostic.data, to every server. Data supplied by one server can therefore reach another server as though it were that server's diagnostic token, causing rejected requests or incorrect quick fixes. The new tests always supply an empty diagnostic list and miss this ownership problem.
  fix: Preserve diagnostic provenance and echo opaque data only to its producing server; shared diagnostic context can omit foreign data. Test two servers with distinct diagnostic payloads.
  instances: crates/fe-lsp/src/code_action.rs:199

- F3 medium crates/fe-lsp/src/code_action.rs:445: Decoded workspace-edit equality includes freshly minted OperationIds. Consequently, two identical final, command-free actions containing create, rename or delete operations never deduplicate: decoding each reply assigns different IDs even when the WorkspaceEdits are identical.
  fix: Compare edit semantics using a canonical representation that normalizes operation IDs and their dependency references. Add equal resource-operation collision cases in both arrival orders.
  instances: crates/fe-lsp/src/code_action.rs:445
