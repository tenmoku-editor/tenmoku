---
task_uid: "01m90nw4hfqzsdy714xgy026xt"
task: "T810"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Each listed grammar's sample shades its template expressions and statements, not the HTML, via @template.island (crates/fe-workbench/src/tests/embedded_shading_islands2.rs, one test per grammar)"
    required: true
    manual: false
  - id: "C2"
    text: "A grammar whose tree cannot separate islands is left out, and the omission is listed in the close-out"
    required: true
    manual: false
  - id: "C3"
    text: "The grammars' golden samples (extensions/grammars/*/test/*.golden) still pass unchanged"
    required: true
    manual: false
---

# Shade template islands in Jinja, ERB, EJS, Handlebars, Liquid, Razor, Vue, Svelte and Astro (Mac T2205)

# Shade template islands in Jinja, ERB, EJS, Handlebars, Liquid, Razor and Vue/Svelte/Astro

Follow-up to the embedded-shading card: add `@template.island` captures (see that card) to each grammar's injections.scm where the grammar is a template over HTML: extensions/grammars/{jinja,erb,ejs,handlebars,liquid,razor}/injections.scm where those dirs exist (check `git ls-tree main extensions/grammars`), and Vue/Svelte/Astro only if their host tree separates template expressions (`{expr}`, `{{ }}`) from markup; leave out any that don't, with a line in the card's close-out. Each grammar gets a golden-style test over its test/sample file in new file crates/fe-workbench/src/tests/embedded_shading_islands2.rs. No code changes outside the .scm files unless a grammar's islands cannot be expressed as a capture.

## Implementation notes

- **Left out (C2): Liquid.** Its `{% raw %}` body, printed as it is, is no node of its tree: `raw_content` is empty, and the body's bytes sit in `raw_statement` between the tags' tokens. A capture can't cut the body out of an island and keep the `{% raw %}`/`{% endraw %}` tags in, since `Islands::find` subtracts cut text whole, islands inside it too. Cutting the whole `raw_statement` left the tags unshaded (review round 2 F1), so `extensions/grammars/liquid/injections.scm` is unchanged and Liquid has no islands. Its injected layers are shaded as any language's are. `liquid_is_left_out_and_the_others_capture_islands` (not ignored) pins which grammars capture islands. The other eight trees separate their islands, and each has captures and a test. No code changes outside the .scm files.
- **Follow-up for Liquid**: let the innermost capture decide in `Islands::find` (crates/fe-syntax/src/injection.rs): a byte is an island's if the innermost `@template.island`/`@template.text` node holding it is an island. Then Liquid could cut `raw_statement` as text and capture its tag tokens as islands. Razor's and Astro's blocks could also be captured whole, with their elements as text and the islands inside those elements kept.
- **Jinja, ERB, EJS, Handlebars**: PHP's form. The island is the whole tree (`source`, `template`) and the HTML is `@template.text`, cut out of it: `content`, `text`. Blocks whose openings and closings the tree splits into delimiters and statements are still whole tags. Literal bodies are text too: Jinja's `raw_body` and Handlebars' `raw_block_content`. A file with no text other than blanks has no islands, as for PHP.
- **Razor**: Razor's blocks hold their markup, and cutting an element out of an island would also cut the `@item.Name` islands inside it, because `Islands::find` subtracts the cut text after merging. So Razor captures each non-markup child of a control-flow or `@{ }` block (keywords, `razor_condition`, braces, statements, generated per node from the grammar's rules, since a query rejects a child the node can't have). Directives, `@expr`, `@( )` and `@* *@` are captured whole, and so are `@code`/`@functions` blocks (`#any-of?` on the `at_block` keyword), which are C#. `@@` and `@:` lines aren't islands: they print text.
- **Vue, Svelte, Astro**: their own trees are the markup, so the islands are captured directly. Vue: `{{ }}` and directive values. Svelte: `{expr}` and the block tags (`{#if}`, `{:else}`, `{/if}`, `{@const}`, ...). Astro: the frontmatter, `attr={...}`, and a `{...}`'s braces and `permissible_text` but not the elements it holds. Also the `<script>`/`<style>` code, since a template language's injected layers aren't shaded, and these blocks are shaded in a plain `.html` file and were shaded for these languages before islands.
- **Known limit (grammar tree)**: in a Razor `@{ }` or control-flow body, C# statements on separate rows are separate islands, since their indentation isn't a node.
- **Tests**: `crates/fe-workbench/src/tests/embedded_shading_islands2.rs`, a child module of `tests/embedded_shading.rs` through `#[path]`. That reuses its private `workbench`/`open`/`write`/`marks` helpers without making them visible, and avoids `tests/mod.rs`, which T799 holds. Each test registers the extension's wasm, opens its sample in a window tall enough to show the whole file, checks the islands against an inline golden list, every island spelled out whole (review F2), and checks that the editor's marks are exactly `embedded_shading::shade` of them. They're `#[ignore]`d like `blade_twig_php_shade_islands_not_html`, since the gate can't build the wasm. They pass after `scripts/build-grammar-wasm.sh jinja erb ejs handlebars razor vue svelte astro`, which also runs the parity check that keeps the goldens unchanged (C3), with `cargo nextest run -p fe-workbench --run-ignored all islands2`.
- **Copy to share (follow-up)**: the test's `load` (register an extension's grammar from `target/grammar-wasm`) repeats `crates/fe-syntax/tests/embedded_regions.rs:110` and the gallery's `crates/fe-language-gallery/src/sources.rs:177` (`Extension::spec`, crate-private). A public helper in fe-syntax or fe-registry, building the `GrammarSpec` from an extension directory, could serve all three. It's outside this card's scope.
- **Review round 2**: the round-1 notes described a Liquid raw-block test that never landed (a scripted edit missed after rustfmt rewrapped the call). Liquid is left out instead, and its test and golden list are gone.
