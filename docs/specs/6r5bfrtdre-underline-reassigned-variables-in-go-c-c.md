---
task_uid: "01m98z6k6nr30z9t6r5bfrtdre"
task: "T856"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-syntax/tests/reassigned_go_c_java.rs: Go fixtures mark locals and params reassigned by =, ++, += and leave a same-statement := redeclare and never-reassigned bindings unmarked"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-syntax/tests/reassigned_go_c_java.rs: C and C++ fixtures mark reassigned locals and params; a const local and a C++ reference binding are unmarked"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-syntax/tests/reassigned_go_c_java.rs: a Java fixture marks reassigned locals and params; final ones are unmarked"
    required: true
    manual: false
---

# Underline reassigned variables in Go, C, C++ and Java (Mac T2202)

Follow-up to the tree-sitter reassigned-variable underline card: add Go, C, C++ and Java queries under crates/fe-syntax/queries/reassigned/ and register them in crates/fe-syntax/src/reassigned.rs, reusing that card's module and decoration path unchanged. Go: `=`, `++`, `+=` reassign; a `:=` that redeclares in the same statement does not. C/C++: assignment, compound assignment, ++/--; a C++ reference binding and a `const` local are not marked. Java: a `final` local or parameter is never marked. Scope-based, not type-aware, as in the first card.

## Implementation notes

- Reused unchanged: `fe_syntax::reassigned` (its job, two-walk scope
  resolution and `targets` expansion) and fe-workbench's
  `reassigned_underline` decoration path, which picks the new languages up
  through `reassigned_supported`. New in `reassigned.rs`: `Rules::Go`,
  `Rules::C` (C and C++) and `Rules::Java`, which bind locals and parameters
  only (never a file's, package's or class's variables) in block scopes, a
  function's body sharing its parameters' scope; a `@short` role for Go's
  `:=` (a redeclare in the same scope isn't a write); a `@final` role that
  makes the binding captured with it unmarkable (C/C++ `const`, C++
  references, Java `final` and resources); C declarator expansion in
  `targets`; and per-language skips for names that aren't uses (Go struct
  literal keys, C++ qualified names, C macro names, Java member, label and
  annotation names).
- The fixture helpers of `tests/reassigned.rs` moved to
  `tests/support/reassigned.rs` (scope added by respec) and both reassigned
  tests share them, rather than copying them into the new test.
- C++ is an extension by default (not in fe-syntax's default features), so
  its fixture is `#[cfg(feature = "cpp")]` and runs with
  `cargo nextest run -p fe-syntax --features cpp`. In a default build the
  C++ query compiles against the extension's grammar by name, as
  `indent.rs`'s cpp query does; `wasm_parity` pins it to the crate's
  version.
- Known limits, as for scripts: a local is visible throughout its block, so
  a use before a shadowing declaration later in the same block resolves to
  the shadow; resolution isn't type-aware.
- Follow-up outside scope: `crates/fe-workbench/src/reassigned_underline.rs:1`
  still names only JavaScript, TypeScript, TSX and Python in its module doc.
