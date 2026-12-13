---
task_uid: "01m9pvj9a1hfev308q0etr221k"
task: "T2494"
rev: 3
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T975

Findings of the review of T975 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-gpui/src/element/scroll_jump_shape_tests.rs:76: Both equivalence tests use NoopTextSystem, including the test naming Menlo. It assigns GlyphId(1) to every ASCII digit, so these tests still pass if Digits::layout selects the wrong digit from its glyph table. They therefore miss incorrect line-number contents in the new shaping bypass and do not establish equivalence with actual font shaping.
  fix: Give synthetic digits distinct glyph IDs and verify their mapping across reordered and repeated numbers. Add platform-backed equivalence coverage for the editor font, using the existing CoreText test setup in crates/fe-gpui/tests/default_fonts.rs as a reusable starting point, and check glyph IDs, positions, widths, and fallback behavior.
  instances: crates/fe-gpui/src/element/scroll_jump_shape_tests.rs:34, crates/fe-gpui/src/element/scroll_jump_shape_tests.rs:76


## Scope note (lead, 12-13)

Test-only: no change to `fe-display` layout.rs, benches or PERF.md. Put the distinct-glyph text system and the macOS platform-backed equivalence test in `scroll_jump_shape_tests.rs` (in-crate, so it reaches `Digits`), with the platform part under `cfg(target_os = "macos")`. Reuse `tests/default_fonts.rs`'s CoreText setup rather than copying it: if sharing it needs a helper moved into fe-gpui test support, or touches files outside this scope, block and name them. `element.rs` is in scope only for a test hook if one is needed.

## Implementation notes

Done: `noop` in `scroll_jump_shape_tests.rs` gives each digit its own glyph, and
`placed_numbers_are_laid_out_as_shaped` checks each placed number's glyphs,
over reordered and repeated numbers.

`coretext_places_line_numbers_as_it_shapes_them` (macOS) checks the placed
numbers against CoreText's shaping in the editor font at three sizes, and that a
number longer than the probe, or one in Georgia's proportional figures, is
shaped. `MacPlatform::new` panics off the main thread, so `mod shaped` and
`with_app` moved from `tests/default_fonts.rs` to `tests/support/core_text.rs`,
included with `#[path]` by both. Every fe-gpui lib test run on macOS now builds
the text system before `main`.

`mod shaped` is also copied in `crates/fe-gpui/tests/non_latin_text.rs`,
`markup_styles.rs`, `styled_spans.rs` and
`crates/fe-workbench/tests/bundled_fonts.rs`: a follow-up could share it.
