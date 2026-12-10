---
task_uid: "01m9cjt1kget6m3z8wpt61zq6g"
task: "T2461"
rev: 3
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "Regression test a_python_fence_leaves_its_parens_out_of_markup_raw (crates/fe-syntax/tests/injected_raw_gaps.rs) fails at base and passes with the fix"
    required: true
    manual: false
  - id: "C2"
    text: "An injected block whose language resolved draws its uncaptured gaps in the editor's ink, not markup.raw; a fence in a language we lack keeps markup.raw"
    required: true
    manual: false
  - id: "C3"
    text: "grammar_colour_distinction.rs no longer allows markup.raw against string, and passes"
    required: true
    manual: false
  - id: "C4"
    text: "Every changed golden is listed in Implementation notes with why it changed; the golden tests pass"
    required: true
    manual: false
---

# Injected code in a fenced or raw block draws its uncaptured gaps in markup.raw, the string colour: ( "hello" ) reads as one string (T2118 follow-up)

Found by T2118's colour-distinction audit (crates/fe-config/tests/grammar_colour_distinction.rs).

A fenced or raw code block that injects a language keeps its outer `markup.raw` capture over the
text the injected grammar leaves uncaptured. Markdown does this on purpose
(crates/fe-syntax/queries/markdown.scm:4, "so a fence in a language we lack still stands out"),
and Typst's raw blocks do the same (extensions/grammars/typst/highlights.scm, `(raw_blck ...) @markup.raw`).
In Yohen and Hakuji `markup.raw` is Oribe, the string colour, so in

    ```python
    print("hello")
    ```

the `(` and `)` around the string are drawn in the string's colour and `("hello")` reads as one string
(extensions/grammars/typst/test/sample.typ.golden:65).

Fix: where an injection resolved and covers the block, don't draw the outer raw capture over the
injected code's gaps (they take the editor's ink, as in a file of that language); keep `markup.raw`
for a block whose language isn't available. Then drop the `markup.raw` / `string` entry from ALLOWED
in grammar_colour_distinction.rs and add a Markdown sample fence with a string in it.

Regression test: `a_python_fence_leaves_its_parens_out_of_markup_raw` in the new file
crates/fe-syntax/tests/injected_raw_gaps.rs, using only the base API: highlight a Markdown document
holding the python fence above and assert the `(` and `)` around the string carry no `markup.raw`
capture, while a fence in a language we lack still does. It fails at base.

Other goldens with `markup.raw` inside injected blocks (jinja, gleam, rst, vue, julia, xml) may change;
regenerate only those the fix really changes and name them in Implementation notes.

## Implementation notes

- `injection.rs` `uncover_raw` takes `markup.raw` off the host's spans over an
  injected layer's ranges, reusing `subtract`. It runs at every depth. The
  markup list (`Highlights::markup`) is unchanged, so only the colour changes.
- Changed goldens:
  - `crates/fe-syntax/tests/golden/markdown.md.golden`: the sample gained a
    python fence with a string; the `sh` and `rust` fences' gaps are no longer
    `markup.raw`.
  - `extensions/grammars/typst/test/sample.typ.golden`: the python raw block's
    gaps, the parens around `"hello"` among them.
  - `extensions/grammars/rst/test/sample.rst.golden`: `:math:` text is injected
    LaTeX, so its backticks, ` r` and `2` are no longer `markup.raw`.
- `src/injection/tests.rs` `markdown_inline_and_fenced_code_are_highlighted`
  asserted `(" ", "markup.raw")` inside a rust fence. That encoded the old
  behaviour, so the line is removed.
