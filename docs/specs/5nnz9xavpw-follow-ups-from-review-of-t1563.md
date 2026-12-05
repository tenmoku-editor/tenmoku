---
task_uid: "01m8cy5tv2p7mm2f5nnz9xavpw"
task: "T2168"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1563

Findings of the review of T1563 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-workbench/src/vim_host.rs:168: Both map-stop reasons remain separately translated sentence fragments passed into gpui-vim-map-keys-not-run. Translators cannot control the complete sentence's grammar, and independent fallback can mix languages. This leaves the spec's explicit whole-message migration incomplete.
  fix: Represent each complete map-stop sentence with a catalogue message or use a selector on a stable reason identifier. Adjust end_vim_host to accept that representation while preserving its completion and existing-message checks, and verify both English outputs remain unchanged.
  instances: crates/fe-workbench/src/vim_host.rs:168, crates/fe-workbench/src/vim_host.rs:169, crates/fe-workbench/l10n/en-US/workbench.ftl:234, crates/fe-workbench/l10n/en-US/workbench.ftl:235

## Implementation notes

- F1: `EditorView::end_vim_host` takes the whole sentence from its caller;
  `fe-workbench` has one catalogue message each for a quit and for a command
  that finishes later, and `gpui-vim-map-keys-not-run` is gone. English output
  is unchanged, asserted by `a_stopped_map_says_why`.
- Reused the `window`, `write`, `active` and `draw` helpers of
  `vim_host_tests.rs`.
