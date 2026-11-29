---
task_uid: "01m55w1fnf44hvphr34fkbc2qt"
task: "T975"
rev: 2
type: "feature"
complexity: "m"
criteria: []
---

# Cut jump-scroll prepaint: shaping a thousand-row jump's new rows (plain, highlighted, wrapped)

T818's headless scroll bench (`cargo bench -p fe-gpui --bench scroll`, PERF.md "Scrolling, headless") puts jump-frame prepaint p50 at 2.9-3.3 ms with a much longer tail, nearly the whole frame; paint and present are small. Profile prepaint on jump/1m-plain, jump/7mb-rust and jump/1m-plain-wrapped, cut the cost of laying out and shaping the ~1000 new rows, and re-measure with the bench. Do this after the quiet-machine re-run confirms the misses are real.

## Implementation notes

Profiled with `sample` on the release bench binary (load 7-25, 2026-11-28).

- **jump/1m-plain and jump/1m-plain-wrapped:** almost all of prepaint is
  CoreText through GPUI's `WindowTextSystem::layout_line`, in two halves of
  about the same size: the ~40 visible text rows, and the ~40 line numbers
  in the gutter, each a separate `layout_line` call that misses GPUI's
  two-frame line cache on a jump. Per call, the attributed string, a
  `CTFont` copy (`clone_with_font_size`, about a quarter) and the typesetter
  cost more than the few chars of a number do.
- **Line numbers are now placed, not shaped.** `TextMeasure::shape_digits`
  (fe-display `layout.rs`, defaulting to `shape`) is what the gutter calls;
  fe-gpui's `StyledShaper` probes the plain face once a frame with every
  ordered digit pair side by side (`DIGIT_PAIRS`, a GPUI cache hit after the
  first frame) and, if every digit is one glyph of its own at a fixed pitch
  (tabular figures, no kerning, ligature or contextual form between any two
  digits), places a number's glyphs at the probe's own x positions
  (`Digits`). Anything else (another face, a non-tabular font, a number
  longer than the probe) is shaped as before. Tests:
  `element::scroll_jump_shape_tests`.
- **Reused:** `StyledShaper`, `Shaper::line`, `colour_runs`; the three
  copies of the one-run `TextRun` literal in `element.rs` became `whole_run`.
- **What's left for plain rows** is CoreText shaping the text rows
  themselves (about 95% of prepaint after the change). Cutting that needs
  batching rows into one CoreText call or bypassing GPUI's shaper, both
  GPUI-internal with rendering-fidelity risk; not attempted.
- **jump/7mb-rust regressed to ~75 ms p50** (2.2 ms at T974), outside this
  card's scope: `fe_syntax::injection::DocRun::add` (T649, 2026-11-15, which
  moved Rust `///` and `//!` to `injection.doc-prefix`) walks the doc
  line's parent's children from the first to find the run of doc lines it's
  in. In the bench's file the parent is the root, with ~77k children, so
  each visible doc comment walks tens of thousands of siblings and reads
  each one's text (`is_line`): `Painter::find` and `DocRun::is_line` are
  ~all of the frame's prepaint. The lead filed the fix as T2226; PERF.md
  notes the regression and points there.
- **Re-measured** (PERF.md "Scrolling, headless", T975 table): base and
  this commit's bench binaries alternated, five rounds, load 13-15.
