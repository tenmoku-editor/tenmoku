---
task_uid: "01ma3rbnnbj88ps0fz9sx7vsgx"
task: "T2572"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "docs/decisions/kg1gmjce2n-plugin-viewers.md's status line says approved 2026-12-18 by the user, and its open-questions section records Q1-Q4 as decided above"
    required: true
    manual: false
  - id: "C2"
    text: "Q2's refusal is consistent through the record: rg -n 'combined warning|read-plus-net' docs/decisions/kg1gmjce2n-plugin-viewers.md shows no text that still allows net for a viewer plugin"
    required: true
    manual: false
---

# Mark the plugin viewers design approved: plugins.json beside the index, no net for viewer plugins, view-only, PDFium decided after V0

## Change

The user approved the plugin viewers design on 2026-12-18, in session with the lead ("Approve the PDF
design"), with the lead's recommended answers to its four open questions. Record it in
`docs/decisions/kg1gmjce2n-plugin-viewers.md`, as da6da5d37 recorded plugins stage 3's approval:

- Status line: **approved** 2026-12-18 by the user, replacing "proposed". Keep the rest of the
  preamble's wording, except where it says no implementation card is filed: cards are now filed in §10's
  order, V0 and V1 first.
- "Open questions for the user" becomes "Decisions", one line each:
  - **Q1:** plugin entries go in a sibling signed `plugins.json`; apps already shipped keep reading
    `index.json`.
  - **Q2:** `net` is **refused** to any plugin that claims file types (`viewers`), not allowed behind a
    warning. Update §9's Q2 paragraph and the places that describe the read-plus-net warning for viewers
    (§9, and V1's row in §10: V1 refuses the `net` + `viewers` combination at manifest validation instead
    of adding a warning) to match.
  - **Q3:** view-only is the scope; form filling and annotations would be a separate later design.
  - **Q4:** decided after V0 reports: if hayro misses a threshold, the lead brings the numbers to the user
    with the PDFium-for-WASI option and the option of relaxing the threshold.
- Card A's row in §10: mark it landed (T1955).

Docs only. No other file changes.

## Implementation notes

- Besides the listed edits, the §6 and §7 sentences that still treated Q1 and Q4 as open now match the decisions.
- For the lead, when filing V1: its row now refuses `net` + `viewers` at manifest validation, but its scope globs
  don't list `kiln/crates/kiln-plugin/src/manifest.rs` (or that crate's manifest tests). The filed card needs them.
  V2 and T1705 also touch `manifest.rs`.
- Reuse: none; docs only.
