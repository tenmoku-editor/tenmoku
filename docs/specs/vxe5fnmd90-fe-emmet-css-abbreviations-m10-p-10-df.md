---
task_uid: "01m9eq2ah92nrk6yvxe5fnmd90"
task: "T468"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-emmet test file expand_css passes: m10, p:10, df, w100p, bgc#fff, m10-20, m10--5, pos:a, lh1.5, m10!, m10+p5 and d:f expand to the expected declarations, m expands to margin: $1; with a stop, bgi matches background-image"
    required: true
    manual: false
  - id: "C2"
    text: "fe-emmet test file expand_css passes its malformed cases (m10-, #, :::) without a panic, and is_known accepts df and rejects zzz for Syntax::Css"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-emmet passes with the markup tests unchanged"
    required: true
    manual: false
---

# fe-emmet: CSS abbreviations (m10, p:10, df, w100p, bgc#fff, m10-20) expand to declarations with tabstops (Mac T2443)

# fe-emmet: CSS abbreviations (m10, p:10, df, bgc#fff) expand to declarations with tabstops

Part 2 of the Emmet engine (T2442 made the crate and the markup side).
This card adds `Syntax::Css`: Emmet's CSS abbreviations expand to
`property: value;` snippet text, used in CSS, SCSS and Less files and inside
`<style>` in the markup languages (the Expand Abbreviation card decides where). Headless, no
caller yet.

## What to build

In `crates/fe-emmet`:

- `expand(abbr, &Options { syntax: Syntax::Css, .. })` and
  `is_known(word, Syntax::Css)`, replacing T2442's `Error::Unsupported`.
- Lookup: Emmet's `snippets/css.json` (MIT, emmetio/emmet, same pinned
  commit as T2442's `html.json`), exact key first (`df` →
  `display: flex;`, `pos:a` → `position: absolute;`, `bgc` →
  `background-color: $1;`), then a property the abbreviation abbreviates:
  its chars in order, preferring starts of the property's words, ties to
  the shorter name (`bgi` → `background-image`). `is_known` is true for
  a table key or a property so matched.
- Values after the property part: numbers with units (`m10` → `10px`,
  `w100p` → `100%`, `m1e` → `1em`, `m1.5r` → `1.5rem`, `m-10` →
  `-10px`), unitless for `line-height`, `opacity`, `z-index`, `flex`,
  `flex-grow`, `flex-shrink`, `order`, `font-weight`; several values by
  `-` (`m10-20` → `10px 20px`, `m10--5` → `10px -5px`); colours `#f` →
  `#fff`, `#f0` → `#f0f0f0`, `#abc` kept; `!` suffix → ` !important`;
  keyword values after `:` (`d:f` → `display: flex;`, `fw:b` →
  `font-weight: bold;`) from the table's keyword list. An empty value is
  a tabstop: `m` → `margin: $1;$0`.
- Several abbreviations joined by `+` (`m10+p5`) make one declaration per
  line.
- Same bounds as T2442 (output cap, no panic on malformed input).

## Files

- `crates/fe-emmet/src/css.rs`, `crates/fe-emmet/src/lib.rs`,
  `crates/fe-emmet/src/data.rs`, `crates/fe-emmet/data/css.json`,
  `crates/fe-emmet/README.md`
- `crates/fe-emmet/tests/expand_css.rs`
- `THIRD_PARTY.md` (extend T2442's row to name css.json)

## Precedent

Card 01 (same crate, same data handling); `861b4bbfb` (fe-structural).

## Reuse

Card 01's parser front end for `+` and `!`, its data loader (`data.rs`,
`OnceLock`) and its output escaping; `Snippet::parse`
(`crates/fe-editor/src/snippet.rs:86`) in the tests.

## Tests (new file `crates/fe-emmet/tests/expand_css.rs`)

`m10`, `p:10` → `padding: 10px;`, `df`, `w100p`, `bgc#fff`, `m10-20`,
`m10--5`, `pos:a`, `m` (a stop through `Snippet::parse`), `bgc` exact,
`bgi` fuzzy, `lh1.5`, `m10!`, `m10+p5`, `d:f`; `is_known("df", Css)`,
`!is_known("zzz", Css)`; malformed (`m10-`, `#`, `:::`) is an error or
literal, never a panic.

## Implementation notes

- Reused: `data.rs`'s `OnceLock` loader pattern for `css.json`; `Snippet::parse` in the tests. Card 01's parser (`parse.rs`) is the markup grammar (`>`, `.`, `[]`), so CSS has its own small splitter on `+`/`!` in `css.rs`; no shared piece to extract.
- `css.json` has no `df` or `pos:a` key: both resolve as a key plus a keyword (`d`+`f`, `pos`+`a`), and `bgc` gives the table's `${1:#fff}` default rather than a bare `$1`.
- Removed `css_is_not_supported_yet` from `tests/expand_markup.rs`: it asserted the behaviour this card replaces. `wrap` in CSS stays `Unsupported`.
