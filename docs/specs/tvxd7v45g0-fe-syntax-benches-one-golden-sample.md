---
task_uid: "01m9mp1z9be0z6tqtvxd7v45g0"
task: "T2489"
rev: 2
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "crates/fe-syntax/benches/support/mod.rs has one golden-sample loader (the sample file for a language name, never its .golden output, None/Err when there is none); tree_ratio.rs's sample and wasm.rs's golden_sample are removed and both benches call it; wasm.rs declares mod support like the other benches"
    required: true
    manual: false
  - id: "C2"
    text: "cargo clippy -p fe-syntax --benches -- -D warnings and cargo bench -p fe-syntax --no-run pass"
    required: true
    manual: false
---

# fe-syntax benches: one golden-sample loader in benches/support, used by tree_ratio and wasm (T2173 F1)

Findings of the review of T2173 that don't block the merge (below merge.block_severity):

- F1 low crates/fe-syntax/benches/wasm.rs:315: golden_sample duplicates the existing golden-sample discovery and reading helper, sample, at crates/fe-syntax/benches/tree_ratio.rs:30. Both serve the same purpose for these fixtures. Unlike the other acknowledged copies, this duplication is missing from Implementation notes, so it does not satisfy the repository's reuse-or-document requirement.
  fix: Share the sample loader through bench support if scope permits; otherwise document both helpers with file:line references in Implementation notes so the lead can arrange the shared implementation.
  instances: crates/fe-syntax/benches/wasm.rs:315

## Implementation notes

`golden_sample` in `crates/fe-syntax/benches/support/mod.rs` is the former
`wasm.rs` helper, moved; both benches use it through the existing `support`
module. It also matches samples with no extension (`gitattributes`,
`gitcommit`, `gitconfig`, `gitrebase`), which `tree_ratio`'s own helper
skipped, so `tree_ratio` now measures those languages too.
