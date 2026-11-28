---
task_uid: "01m8hvpb07sr2mmf8ypcrgmnzp"
task: "T771"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-syntax/tests/operator_highlights.rs: for rust, python, javascript, typescript, tsx, go, c, java (and cpp under its feature) a snippet using every operator token listed in the spec highlights each one as operator, and the spec's non-operator cases hold (Rust generic \u003c\u003e and closure | are punctuation.bracket, macro ! stays function.macro; TS type_parameters and C++ template \u003c\u003e are punctuation.bracket; Java generic \u003c\u003e are not operator)"
    required: true
    manual: false
  - id: "C2"
    text: "The nine golden files are regenerated with UPDATE_GOLDEN=1 and their diff only adds operator spans or moves the spec's \u003c\u003e to punctuation.bracket; no other capture changes; the close-out gives added operator spans per language"
    required: true
    manual: false
  - id: "C3"
    text: "extensions/grammars/cpp/highlights.scm is the C++ built-in's new concatenation and cpp_extension_is_as_built_in passes; cargo nextest run -p fe-syntax passes with default features and with --features cpp"
    required: true
    manual: false
  - id: "C4"
    text: "No theme file changes: Yohen's operator and punctuation stay #a89a8c"
    required: true
    manual: false
  - id: "C5"
    text: "The close-out says whether the new operators draw grey in the editor path (Syntax::checked_highlights then styled_highlights) for a Rust file, naming T2210 if that bug hides them"
    required: true
    manual: false
---

# All operators one colour: capture every operator token as @operator in the Rust, Python, JS/TS/TSX, Go, C, C++ and Java queries (Mac T2217)

USER request (11-28): "All operators grey" in Yohen. Some operators draw grey and some white. Yohen gives `operator` and `punctuation` the same #a89a8c (crates/fe-config/themes/yohen.toml ~318), but most grammars' bundled queries capture only some operator tokens. The rest get no highlight and draw in the foreground colour. Fix it in our query files so every operator token is `@operator`. Do NOT change any theme.

## What upstream captures (checked against each grammar.json, 11-28)

- Rust (tree-sitter-rust 0.24.2): only `*` `&` `'`. Missing: `!= % %= && &= *= + += - -= -> .. ... ..= / /= << <<= <= = == => >= >> >>= ? @ ^ ^= |= ||`, plus unary `!`, binary `<` `>` and `|`.
- Java (0.23.5): only `@`. Missing: `! != % %= & && &= * *= + ++ += - -- -= -> / /= << <<= <= = == >= >> >>= >>> >>>= ^ ^= | |= || ~`, plus binary `<` `>` and ternary `? :`.
- C (0.24.2): 16 captured. Missing: `! % %= &= *= / /= << <<= <= >= >> >>= ^ ^= | |= ~` and conditional `? :`.
- C++ (0.23.4): its own query has no operators, and it runs after C's crate query, not our c.scm. Needs C's missing list plus `<=> ->* .*` and `and or not xor bitand bitor compl not_eq and_eq or_eq xor_eq`.
- JS/TS/TSX (0.25.0 / 0.23.2): a full list. Missing only ternary `? :` and spread/rest `...`.
- Go (0.25.0): missing only `&^` `&^=`. go.scm goes BEFORE the crate query (earlier patterns win).
- Python (0.25.0): missing only matmul `@`.

## Where

Our query goes after the crate's ("Ours. After the crate's query, so these win"), except Go's. Add to rust.scm, python.scm, javascript.scm (shared by JS, TS and TSX: use only node names all three grammars have), go.scm, c.scm and java.scm. New: queries/cpp.scm and queries/typescript.scm, wired last into the cpp, typescript and tsx entries in language.rs. C++ ships as an extension, so regenerate extensions/grammars/cpp/highlights.scm as the new concatenation and add cpp.scm to cpp_extension_is_as_built_in (precedent: d2ffe5c3e, C# properties; no version bump). Then regenerate the goldens (`UPDATE_GOLDEN=1 cargo nextest run -p fe-syntax golden`) and read the diff. Leave the samples alone; the new test holds the snippets.

## Tokens that are not always operators

- Rust `<` `>`: operator only in `binary_expression` and in macro `token_tree`s. Generics stay `punctuation.bracket` as upstream has them; bracketed_type and for_lifetimes stay as they are.
- Rust `|`: operator in `binary_expression`, `or_pattern` and token trees. Closure-parameter pipes (`closure_parameters`, and `||` if the grammar lexes a no-argument closure that way: check the tree) become `punctuation.bracket`.
- Rust `!`: operator in `unary_expression` and token trees. A macro call's `!` stays `function.macro`; never-type and inner-attribute `!` stay as they are.
- Rust `=>`, `->`, `?` (try and `?Sized`), `..` (ranges, struct base, rest patterns), `@` bindings: operator, matching Python's `->` and JS's `=>`.
- Rust `*` `&` `'` (deref, glob, pointer, reference, lifetime): upstream's operator, unchanged. `::` `:` `;` `,` `.` `#` `$` unchanged.
- Rust operators inside macro arguments and attributes become operator. The grammar doesn't parse token trees, and strings there already keep `string`.
- JS/TS ternary `? :` and spread/rest `...`: operator, by context. TS optional `?`, `?:`, `-?:`, `+?:` and type-annotation `:` are type syntax and stay uncaptured. TS `!` non-null and `|`/`&` in types are already operator. TS `type_parameters` `<>` (painted operator by JS's bare list) move to `punctuation.bracket` in typescript.scm, matching `type_arguments`.
- C/C++ `? :`: operator only in `conditional_expression`. Other `:`, `...` and `::` are unchanged. Pointer `*` and `&` stay operator as upstream has them. C++ `template_argument_list` and `template_parameter_list` `<>` move to `punctuation.bracket` in cpp.scm.
- Java `<` `>`: operator only in `binary_expression`. Generics stay uncaptured, as Java ships no punctuation captures. `? :`: operator only in `ternary_expression`; the wildcard `?` is unchanged. `->` (lambdas, switch rules): operator. `::`, `...` and `@` are unchanged.
- Python `@`: operator only in `binary_operator`. The decorator `@` is unchanged.

If any other test pins a span that moves, block for a respec rather than widening scope.

Out of scope: themes; punctuation gaps (Python and Java have no punctuation captures); other grammars (C#, Kotlin, Ruby, the CUDA extension, ...); Wolfram (already captures); the editor draw path (T2210); the Mac-only screenshot PNGs in fe-gpui and fe-workbench, which a follow-up refreshes.

## Implementation notes

- Queries: rust.scm, python.scm, javascript.scm, go.scm (before the crate's,
  as the spec says), c.scm and java.scm gain the missing operators; new
  queries/typescript.scm (after javascript.scm for typescript and tsx) and
  queries/cpp.scm (after the C and C++ crate queries). Context-only tokens
  are captured under their parents: Rust `/` and `!` stay off the bare list
  because doc-comment markers (`///`, `//!`) have `/` and `!` children inside
  `line_comment`, and a bare capture would paint them inside the comment.
- A query `([(a) (b)] "x" @c)` is a sibling sequence, not "x under a or b";
  each parent has its own pattern. C++ has no `preproc_unary_expression`
  node (it's aliased), so cpp.scm captures `~` under `unary_expression` only,
  which leaves a destructor's `~` alone.
- Rust: a no-argument closure is two `|` tokens, so `closure_parameters "|"`
  brackets `||` too (checked in the test).
- TypeScript, beyond the spec's list: a conditional type's `? :`
  (`T extends U ? X : Y`, the ternary at the type level) and a tuple type's
  rest `...` (`rest_type`) are operators, in typescript.scm. Optional `?`,
  `?:` and type annotation `:` stay uncaptured.
- cpp.scm repeats c.scm's operator list instead of layering c.scm, because
  C++ doesn't take c.scm (its designator `property` rule would change
  C++'s other captures).
- extensions/grammars/cpp/highlights.scm is the C crate query + the C++
  crate query + cpp.scm; cpp_extension_is_as_built_in reads cpp.scm at run
  time, as the C# test does.
- cpp_extension_is_as_built_in already failed at the base: T393
  (ed5ffa668) added three `concatenated_string` raw-string patterns to
  queries/cpp-injections.scm and didn't copy them into the extension. C3
  needs this test to pass, so a respec added
  extensions/grammars/cpp/injections.scm to scope, and it's now a copy of
  cpp-injections.scm (no version bump, as with highlights.scm). The CUDA
  extension's copies of the C++ queries are out of scope and keep the old
  text.
- The test's helpers are compiled with every feature but used only by
  feature-gated tests, so they carry `#[allow(dead_code)]`, as in
  java_ecosystem_names.rs (the syntax_features stage runs clippy one
  feature at a time).
- Goldens: the spans added per language are Rust 52 operator spans; Java
  25; C 8; C++ 3 (`!`, ternary `? :`), with 8 template `<>` pairs moving to
  punctuation.bracket; JavaScript 3 (`...`, `? :`); TSX 2 (`? :`);
  TypeScript 1 (`...`), with 5 type-parameter `<>` pairs moving to
  punctuation.bracket; Python 0 and Go 0 (their samples have no `@` or
  `&^`). The golden format merges neighbouring tokens that have the same
  highlight, so two lines change shape without any capture changing: C++
  `optional<T*>`'s old `operator "*>"` becomes `operator "*"` +
  `punctuation.bracket ">"`, and TypeScript `makeCache<…>(`'s `>` now joins
  the `(` as `punctuation.bracket ">("`.
- Editor path (C5): a throwaway fe-gpui test ran a Rust snippet through
  Syntax::checked_highlights and then styled_highlights with Yohen's palette.
  Every new operator drew #a89a8c: `->`, `=`, `+`, `-`, `/`, `!=`, `&&`,
  unary `!`, binary `<`, `||`, `>=`, `<` in a macro's token tree, and the
  closure `|` (punctuation, the same grey). T2210 doesn't hide them on this
  path.
- Reused: the span-dump test pattern of java_member_highlights.rs; the
  run-time-read assert_as_built_in pattern of csharp_extension_is_as_built_in.
  No theme files changed.
