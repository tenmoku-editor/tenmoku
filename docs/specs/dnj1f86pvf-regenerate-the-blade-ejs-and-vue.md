---
task_uid: "01m8m0ce568c0h5wdnj1f86pvf"
task: "T432"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh blade ejs vue rewrites only these three goldens, and the diff only adds operator spans for injected-JS ternary ?/: and spread/rest ... (with the string/number splits around them)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/build-grammar-wasm.sh with no languages passes 96 of 96"
    required: true
    manual: false
---

# Regenerate the blade, ejs and vue extension goldens for T2217's ternary and spread operators in injected JavaScript (Grammars run 46225089623) (Mac T2227)

GitHub's Grammars workflow fails on main 9adb2b8a0 (run 46225089623): `fe-syntax::wasm_parity every_extension_highlights_its_sample` reports 3 of 96 languages, blade, ejs and vue. Cause: T2217 (29f60103e, all operators one colour) added `(ternary_expression ["?" ":"] @operator)` and spread/rest `...` to crates/fe-syntax/queries/javascript.scm, and these three extensions inject JavaScript highlighted with that query. First diffs: blade sample.blade.php:44 (`open ? 'is-open' : ''`), ejs sample.ejs:7, vue sample.vue:23. The new spans are intended; regenerate the goldens (precedents 8e350db8b, 4ff11b64b).

Steps: `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh blade ejs vue`; check the diff only adds operator spans for injected-JS ternary `?`/`:` and spread/rest `...` (and the string/number splits around them); then `scripts/build-grammar-wasm.sh` with no languages passes 96 of 96.

Follow-up for leads: T2217's spec never ran build-grammar-wasm.sh; any card that edits a built-in query that extensions inject (javascript, css, html, ...) should.
