---
task_uid: "01m9p4dsgrbnf2x5ef8jv5h8z4"
task: "T2493"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T2182

Findings of the review of T2182 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-markdown-view/src/mermaid.rs:436: The negative-stroke repair searches the entire SVG, including user-visible text, and deletes everything through the next closing brace. For example, a pie label "a{stroke-width:-1}b" becomes "a{}b". If the closing brace occurs in a later label, intervening SVG markup is deleted too. This repair also runs on previously supported diagram types.
  fix: Restrict negative-stroke repair to CSS declarations within style elements, preserving text and unrelated declarations. Add regression coverage for literal matching text, including braces split across labels.
  instances: crates/fe-markdown-view/src/mermaid.rs:436

## Implementation notes

- F1's main fix was already on the base: `9adb2b8a0` (T2219) keeps the repair out of text and
  covers braces split across labels (`crates/fe-markdown-view/tests/mermaid_label_repair.rs`).
- What was left was "preserving unrelated declarations": `empty_negative_widths` emptied a rule
  that began with a negative stroke width, losing its fill, and missed one that listed it later
  (a `classDef` can write either). It now drops only that declaration.
- Reused the existing `repair` pass and `mermaid_types.rs`'s style set-up; no new helpers.
