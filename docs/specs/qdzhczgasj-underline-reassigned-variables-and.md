---
task_uid: "01m8hsacsd35zdp4qdzhczgasj"
task: "T475"
rev: 1
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "crates/fe-syntax/tests/reassigned.rs: a JS/TS/tsx fixture marks a `let` and a parameter that are later assigned (=, +=, ++, destructuring target) at the declaration and every use, and does not mark a `const`, a never-reassigned `let`, or a shadowing inner binding of the same name"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-syntax/tests/reassigned.rs: a Python fixture marks a variable or parameter reassigned by =, +=, a for target or walrus, resolves `nonlocal`/`global` assignments to the outer binding, and marks nothing for a single initialising assignment"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-workbench/src/tests/reassigned_underline.rs: an open .ts and .py buffer yields DecorationKind::SyntaxUnderline with Tint::Muted over the reassigned ranges, updates after an edit that adds or removes the assignment, and a Rust buffer gets none from this path (rust-analyzer mutable marks unchanged)"
    required: true
    manual: false
  - id: "C4"
    text: "The module doc of crates/fe-syntax/src/reassigned.rs states the limits: scope-based not type-aware; eval, with, star-imports and other dynamic scope mark nothing"
    required: true
    manual: false
---

# Underline reassigned variables and parameters in TypeScript/JavaScript and Python, found with tree-sitter

JetBrains underlines variables and parameters that are reassigned. We have this for Rust already: rust-analyzer's `mutable` semantic-token modifier is drawn as DecorationKind::SyntaxUnderline in crates/fe-workbench/src/lsp_semantic_tokens.rs (`modifier_marks`). Rust stays as is. This card computes the same mark ourselves with tree-sitter for TypeScript/JavaScript (incl. tsx) and Python.

Design
- New module crates/fe-syntax/src/reassigned.rs plus per-language queries crates/fe-syntax/queries/reassigned/{javascript,typescript,python}.scm (include_str! like queries/definitions/*.scm in outline.rs; language lookup via crates/fe-syntax/src/language.rs). No grammar ships a locals query, so these are ours. A query captures binding sites (@binding: let/const/var declarators, params, for-in targets, destructuring patterns, catch params, Python assignment/for/with/as) and assignment targets (@assign: `=`, compound `+=`, `++`/`--`, destructuring-assignment targets, Python augmented assignment and walrus).
- Resolution is scope-based, not type-aware: walk up from an assign target to the nearest scope (function/block/module/class body) that declares that name before the assignment; the binding is "reassigned" if any assignment targets it after its declaration. Return the byte ranges of the declaration and every use of that binding. A `const` or a first initialising assignment is not a reassignment. Python `global`/`nonlocal` and JS closures that assign an outer binding count as reassignment of the outer one; where resolution is ambiguous (eval, `with`, star-imports, dynamic scope) mark nothing. Document these limits in the module doc.
- fe-workbench produces the decorations: a Decoration::new(range, DecorationKind::SyntaxUnderline(<token colour name>), Tint::Muted) for each range, the same shape as modifier_marks, refreshed on edits like the other syntax-derived decorations (model on crates/fe-workbench/src/spell_squiggles.rs and lsp_highlights.rs). When rust-analyzer's mutable marks cover a range, do not double-draw.
- The `editor.underline_reassigned` off switch is a separate follow-up card (its settings files overlap T2196). Keep the producer behind one function the setting can gate later; marks are always on in this card.
- Out of scope: the setting (follow-up card); LSP documentHighlight Write kinds (crates/fe-lsp/src/document_highlight.rs) as a fallback; Go, C/C++, Java (follow-up card); type-aware analysis.

## Implementation notes

- `fe_syntax::reassigned` / `reassigned_job`: the query (`queries/reassigned/`; `javascript-using.scm` holds `using`, which TypeScript's grammar lacks) captures binding roots and targets; one walk puts each binding in its scope, a second resolves every name through a per-name stack of the open scopes, so the work is linear in the tree. A binding is reassigned when written more than once, or compound-written at all.
- `fe-workbench/src/reassigned_underline.rs` registers itself from `init` (as `lane_marks` does): a provider per open editor, found again 300 ms after a change on a background thread. `enabled` is the single gate for the follow-up setting. Rust has no query, so it never doubles rust-analyzer's `mutable` marks.
