---
task_uid: "01m9cddymyaetjttr0nfar61h3"
task: "T467"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-emmet test file expand_markup passes: ul\u003eli.item*3, div#main.wrap, p{text}, (header\u003enav)+main, div\u003ep^span, ul\u003e.x, a[href=#]{Item $}*2, img, ! and lorem5 expand to the expected text, and Snippet::parse of each puts the tabstops in document order"
    required: true
    manual: false
  - id: "C2"
    text: "fe-emmet test file expand_jsx passes: class becomes className, for becomes htmlFor, void elements end in /\u003e"
    required: true
    manual: false
  - id: "C3"
    text: "fe-emmet test file extract passes: the abbreviation before the caret is found after text and after a closing \u003e, a quoted attribute with spaces stays whole, is_known accepts div and rejects foo"
    required: true
    manual: false
  - id: "C4"
    text: "fe-emmet test file hostile passes: div*100000, (a*100)*100, 10,000 nested ( and 1 MiB of \u003e each return an error within 50 ms without panicking"
    required: true
    manual: false
  - id: "C5"
    text: "scripts/check-no-gpui.sh passes with fe-emmet listed ok, and THIRD_PARTY.md and NOTICE name Emmet's MIT snippet data"
    required: true
    manual: false
---

# fe-emmet: a headless crate that expands Emmet markup abbreviations (ul>li.item*3, div#main.wrap, p{text}, lorem) to HTML or JSX snippet text with tabstops (Mac T2442)

# fe-emmet: a headless crate that expands Emmet markup abbreviations (HTML, JSX) to snippet text with tabstops

User request (2026-12-09): Emmet in HTML, JSX/TSX, Vue, Svelte, Astro,
templates and CSS/SCSS/Less. This card is the engine only: a new GPUI-free
crate that parses a markup abbreviation and expands it to text in the LSP
snippet grammar, so the editor's snippet engine inserts it and Tab walks its
stops. CSS abbreviations are the next card (same crate). Nothing calls it
yet; the Expand Abbreviation card wires it to a command. Design:
`the Emmet design (drafting notes)` (in the drafting folder; summarized here).

## Why our own crate

crates.io (2026-12-08) has no maintained Emmet crate covering CSS, JSX or
snippet tabstops: `vix-emmet` 3.2.0 (no groups, void tags, CSS, JSX or
tabstops), `glyf-core` 0.5.0 (HTML/JSX only), `codemmet-core` (a
different "Emmet-style for code" language), `emmet` 0.0.0 (empty). The
grammar is small; port the subset from Emmet's reference implementation
(`@emmetio/abbreviation`, `@emmetio/css-abbreviation`, MIT): read it for
behaviour, write the Rust fresh.

## What to build

New crate `crates/fe-emmet` (headless: `scripts/check-no-gpui.sh` checks it
since it isn't in `UI_CRATES`). No dependencies beyond `serde_json` (already
in the workspace) for the data tables.

```rust
pub enum Syntax { Html, Jsx, Css }
pub enum SelfClosing { Html /* <br> */, Xhtml /* <br /> */ }   // Jsx always `/>`
pub struct Options { pub syntax: Syntax, pub self_closing: SelfClosing }
/// The abbreviation ending at the end of `before_caret` (the caret's row up to the caret), as
/// Emmet's extract-abbreviation finds it: back over abbreviation chars, brackets and braces
/// balanced, stopping at whitespace outside them or at `<`/`>` that ends a tag.
pub fn extract(before_caret: &str, syntax: Syntax) -> Option<Extracted>; // { start: usize /*byte in before_caret*/, abbreviation: String }
pub fn expand(abbreviation: &str, options: &Options) -> Result<Expansion, Error>;
pub fn wrap(abbreviation: &str, content: &[&str], options: &Options) -> Result<Expansion, Error>;
/// Whether a bare word (no operator) is worth expanding: a known HTML element or snippet name
/// (for Css, from the next card, a known property abbreviation). `foo` isn't.
pub fn is_known(word: &str, syntax: Syntax) -> bool;
pub struct Expansion { pub snippet: String }
```

`snippet` is LSP snippet syntax: each empty attribute value and each empty
element's content a numbered tabstop in document order, `$0` at the end
when there's no other natural end, literal `$`, `}` and `\` escaped. `\t`
for each indent level (the engine writes it as the buffer's indent unit
and prefixes the row's indentation), `\n` between block elements; inline
elements (`a`, `span`, `b`, `em`, `strong`, …) stay on their parent's line
as Emmet's "inline" list says.

Markup (Html and Jsx):
- element `div`, child `>`, sibling `+`, climb `^` (repeatable), group
  `( )`, multiply `*N` with `$` numbering (`$$` padding, `@-` reverse,
  `@3` start), id `#`, class `.`, attributes `[a=1 b="x y" c]`, text `{ }`,
  implicit tags (`.x` → `div`; inside `ul`/`ol` → `li`, `table` → `tr`,
  `tr` → `td`, `select` → `option`, `em` → `span` for inline parents),
  void elements per HTML (`img`, `br`, `input`, `meta`, `link`, `hr`, …).
- `lorem`, `loremN`, `lipsum` and `p>lorem5` from Emmet's Latin word list,
  the same text every time (no randomness: tests and undo stay
  deterministic).
- Snippets from Emmet's `snippets/html.json` (`!`, `a` → `<a href="">`,
  `link:css`, `input:email`, `btn:s`, …).
- Jsx: `class` → `className`, `for` → `htmlFor`, every void tag `/>`,
  `{text}` text with `{`/`}` kept literal.

`Syntax::Css` is declared here and returns `Error::Unsupported` until the
next card.

Bounds (hostile input, as `fe-editor`'s `snippet.rs` bounds its parser):
at most 1,000 elements and 256 KiB of output, nesting at most 64, `*N`
over the cap an `Error::TooLarge`, parsing linear in the input. Malformed
input (unclosed `[`, `{`, `(`) is an `Error`, never a panic.

Data: `crates/fe-emmet/data/html.json`, `lorem.txt`, copied
from emmetio/emmet (MIT) at a pinned commit named in a header comment
(json: in the crate README instead), `include_str!`'d and parsed once
(`OnceLock`). Add the THIRD_PARTY.md row and the licence text to NOTICE
(as `f2232e918` did for the CSV grammar).

## Files

- `crates/fe-emmet/Cargo.toml`, `README.md`, `src/lib.rs`, `src/parse.rs`,
  `src/markup.rs`, `src/extract.rs`, `src/lorem.rs`,
  `src/data.rs`, `data/html.json`, `data/lorem.txt`
- `crates/fe-emmet/tests/expand_markup.rs`, `tests/expand_jsx.rs`,
  `tests/extract.rs`, `tests/hostile.rs`
- `Cargo.toml` (member and `fe-emmet` workspace dep), `Cargo.lock`
- `THIRD_PARTY.md`, `NOTICE`

## Precedent

`861b4bbfb` (fe-structural, a new headless crate: Cargo.toml, Cargo.lock,
crate files, tests); `f2232e918` (THIRD_PARTY.md and NOTICE for vendored
data).

## Reuse

The output is for `fe_editor::snippet::Snippet::parse`
(`crates/fe-editor/src/snippet.rs:86`); tests parse each expansion with it
(dev-dependency on fe-editor) to prove the stops are where they should be,
rather than writing a second snippet reader.

## Tests (new files)

- `expand_markup`: `ul>li.item*3`, `div#main.wrap`, `p{text}`,
  `(header>nav)+main`, `div>p^span`, `ul>.x`, `a[href=#]{Item $}*2`, `img`,
  `!`, `lorem5`; each expansion's text and the stops' order through
  `Snippet::parse`; `wrap("ul>li*", ["a", "b"])` gives two `<li>`s and
  `wrap("div.box", ["Hello"])` puts `Hello` inside.
- `expand_jsx`: `label.x[for=a]` → `className`, `htmlFor`; `br` → `<br />`.
- `extract`: `hello ul>li` → `ul>li`; `<div>ul>li` → `ul>li`; `a[title="x y"]` whole; `is_known("div", Html)`, `!is_known("foo", Html)`.
- `hostile`: `div*100000` and `(a*100)*100` are `TooLarge` quickly; 10,000
  nested `(`; 1 MiB of `>`; unbalanced brackets: errors, no panic, each
  under 50 ms.

## Implementation notes

- Reused: `fe_editor::snippet::Snippet::parse` reads every expansion in
  `tests/expand_markup.rs` (`assert_stops`) and `tests/expand_jsx.rs`; no
  second snippet reader. `serde_json` (workspace) loads `html.json`. Nothing
  else in the repo parses Emmet or HTML abbreviations.
- Data: emmetio/emmet at `9f0944960ec3f14c994dfbe23a925e55858c7f43`
  (2025-11-15, master). `data/html.json` is `src/snippets/html.json`
  byte for byte; `data/lorem.txt` is `src/markup/lorem/latin.json` as text
  with a `#` header. Emmet's default lists (inline elements, boolean
  attributes, implicit children, `lang`/`charset` variables) are constants
  in `src/data.rs`, whose header names the commit and licence; that is the
  THIRD_PARTY.md row's path, because `fastedit::third_party` only collects
  `.rs`/`.scm`/`.toml` files, so a row naming `data/html.json` would fail
  `rows-have-files`. NOTICE follows its convention: holder and "Licensed
  under the MIT License", the text being `LICENSES/MIT.txt`.
- Stops: carets (empty attribute values, empty content) get fresh numbers
  in document order; a snippet's own fields are renumbered in document
  order too, and fields one snippet numbers alike are one stop (`inp`'s
  `name=${1} id=${1}` mirror each other), which differs from Emmet's
  per-attribute offsets. The first snippet `${0}` (`c` gives
  `<!-- ${0} -->`) is the final stop; otherwise `${0}` is appended.
- Lorem: Emmet's algorithm over a fixed-seed xorshift64*, one generator per
  expansion, so `p*3>lorem` gives three different paragraphs, the same ones
  every time. `lipsum` is an alias; `loremN-M` takes N to M words.
- Bounds: `*N` over 1,000 fails at parse time; elements are counted as they
  are unrolled (a node replaced by its snippet stops counting), so
  `ul>li*1000` (1,001) is `TooLarge` and `li*1000` expands. Nesting beyond
  64 (groups plus `>`) is `TooLarge` too. Every string unrolled, merged or
  generated is charged against the 256 KiB budget before output is written.
  `extract`'s tag check stops an unquoted value at `<`/`>` so a row of `>`s
  is read once.
- Left out, as Emmet options we don't need yet: `label` addon, BEM, `a`'s
  automatic `href` from wrapped URLs, JSX `.{expr}` classes and
  `styleName`, attribute and tag case options, and the extract look-ahead
  past auto-closed brackets (the API takes only the text before the caret).
- Review round 1: an operator with nothing after it (`div>`), an empty
  group and an empty abbreviation are `Invalid`; a void or `/`-closed
  element with content (`br{x}`, `img>span`) is `Invalid` rather than
  `<br>x</br>`; unrolling counts every element and group copy against
  `MAX_STEPS` (16,000), so repeats that make nothing are bounded;
  numbering uses checked arithmetic (`TooLarge` past `usize`); an explicitly
  empty value (`[title=""]`, `{}`) is a stop like an absent one; a value
  with `"` is quoted with `'`, or with both kinds its `"`s are `&quot;`;
  text and children given to a snippet (`c{x}`, wrapping `!`) go in its
  first field or deepest last element instead of overwriting its value;
  `extract` keeps quoted values and `\`-escaped characters whole, returns
  `None` for an unfinished `[` or `{` or a mismatched opener, and reads `_`
  and `.` in tag names. A `(` that closes nothing still ends the
  abbreviation rather than giving `None`, as Emmet does: JSX's
  `return (ul>li` should expand `ul>li`.
- Review round 2: every statement visit costs a step, repeats made zero
  times included; numbering bases overflow `usize` at parse time
  (`TooLarge`), and the reverse offset is added to the base, so `usize::MAX`
  works both ways; an explicitly empty boolean attribute (`[hidden=""]`)
  is a stop; attribute values are always `"`-quoted with `"` written
  `&quot;`, and field placeholders always encode `"`, so a mirror can't
  carry a raw `"` into another attribute; in `extract`, a quote counts only
  where a value opens (after `=`, `[` or a space) and closes (before a space
  or `]`), so `[title=it's]` is whole, and a quoted value left open
  (`a[title="x]`) is `None`.
- Follow-up (review round 2, F12, marked follow-up by the reviewer): an
  unfinished `[` or `{` with a space inside (`div[title=hello world`) still
  extracts the last word (`world`), as Emmet's own extractor does, because
  the backward scan stops at the space before it reaches the opener. Fixing
  it needs a forward pass over the row for bracket context
  (`crates/fe-emmet/src/extract.rs`, `extract`).
