---
task_uid: "01m8e2anrzjpm65zfrfcxptxdf"
task: "T2178"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1736

Findings of the review of T1736 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-lsp/src/signature_help.rs:160: The single-server shortcut also applies when the primary is unavailable and only an add-on remains placed. It sends signatureHelp to that add-on without checking its provider or triggers. An add-on without signatureHelpProvider therefore receives an unsupported request instead of returning Ok(None); the documented legacy behavior does not justify bypassing routing checks for this newly supported case.
  fix: Apply capability and trigger filtering to remaining add-ons regardless of placement count. Add a regression with an unavailable primary and a sole add-on lacking signatureHelpProvider, asserting no request and Ok(None).
  instances: crates/fe-lsp/src/signature_help.rs:160

- F2 medium crates/fe-lsp/src/signature_help.rs:166: The eligibility predicate treats retrigger characters as initial triggers, ignoring context.is_retrigger. If '(' is a primary trigger but only an add-on retrigger, typing it with no help showing asks both servers. The add-on can then supply an answer—or an earlier ineligible server can win—even though its retrigger characters are active only while help is showing.
  fix: Accept retrigger-only characters only when context.is_retrigger is true. Test overlapping trigger/retrigger characters across two servers with help both hidden and showing.
  instances: crates/fe-lsp/src/signature_help.rs:166

## Implementation notes

- F1: the ask-whatever-it-advertises shortcut now needs the buffer to be on its
  lead alone (`lead_of` is placed and it's the only server). A lone add-on is
  filtered by `signatureHelpProvider` and typed characters like any other.
- F2: a retrigger-only character selects a server only when
  `context.is_retrigger`. The editor sets that from whether help is showing
  (`crates/fe-gpui/src/signature_help.rs:231`).
- Reused the add-on test `Fixture`, and `lead_unavailable.rs`'s `tree`,
  `vars_spec` and `assert_add_on_only`.
