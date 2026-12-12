---
task_uid: "01m9b61p1xzpgamxcdy292dp8m"
task: "T2395"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui test virtual_padding passes: padding at an offset widens its row by its columns; the caret steps over it with right and left, a click inside lands at its nearer edge, a copy across it copies only the text, set_inlay_hints doesn't clear it, and it follows an edit before it"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test sticky_header passes: with set_sticky_header(Some(0..1)), after scrolling 100 rows row 0 is drawn pinned at the top with its line number, with editor.sticky_scroll off too, and a click on it reveals row 0"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-gpui passes with the inlay hint, colour swatch and sticky scroll tests unchanged"
    required: true
    manual: false
---

# fe-gpui: virtual padding (blank em-columns at buffer offsets, held apart from inlay hints) and a pinned header row (set_sticky_header), for CSV table mode (T2319 part 1)

# fe-gpui: virtual padding and a pinned header row

Part 1 of 3 of CSV and TSV table mode (split from T2319, sized l). This card
adds the two fe-gpui primitives only; nothing calls them yet, so it lands
alone with no visible change. T2319 (table mode in fe-workbench) uses them.

## Virtual padding

New module `crates/fe-gpui/src/virtual_padding.rs`, built the way
`color_swatches.rs` is (T331, 42d2e739d): its own state on the view, fed into
the frame's inlays in `element.rs` beside the hints and swatches (the
`crate::color_swatches::inlays(view)` line), offsets carried across edits with
`crate::inlay_hints::follow`.

`EditorView::set_virtual_padding(version: Version, padding: Vec<(usize /*offset*/, u32 /*columns*/)>)`:
blank space `columns` em-columns wide (spaces in the editor font) drawn at
each buffer offset, anchored, following edits until set again; one whose
offset an edit deleted text strictly around goes. A version the buffer
doesn't have is ignored, as `set_inlay_hints` does. It is held apart from
`set_inlay_hints` and `set_color_swatches`: setting one never replaces the
others. It paints nothing (no pill, no text). `clear_virtual_padding()` too.

Caret, selections, clicks and vertical motion treat padding as an inlay:
never inside it; a click inside lands at its nearer edge. Copy, find and save
see only the text. Padding, a hint and a swatch at one offset all show, in
the order hint, swatch, padding.

## A pinned header row

`EditorView::set_sticky_header(Option<Range<u32>>)`: these buffer rows are
pinned at the top of the view once they have scrolled off, drawn as sticky
scroll draws its rows (their colours, padding, line numbers; a click reveals
them, `reveal_sticky_header`). It works whatever `editor.sticky_scroll` says
and for a language with no outline, folds or indentation (CSV), so it must
not go through the `enabled` and `model(view)?` early returns in
`element/sticky_scroll.rs` `scopes` / `pinned`. Sticky scroll's own scopes
stack under it, within `max_line_count`.

## Tests (new files)

- `crates/fe-gpui/tests/virtual_padding.rs` (a `TestAppContext` window as
  `tests/inlay_closing_kind.rs` does): padding at an offset widens its row by
  its columns; right and left step over it; a click inside lands at its
  nearer edge; copying a selection across it copies only the text;
  `set_inlay_hints` doesn't clear it; after an edit before it, it follows.
- `crates/fe-gpui/tests/sticky_header.rs`: with `set_sticky_header(Some(0..1))`,
  scrolling 100 rows down draws row 0 pinned at the top with its line number,
  with `editor.sticky_scroll` off too; clicking it reveals row 0.

`cargo nextest run -p fe-gpui` passes with the inlay hint, colour swatch and
sticky scroll tests unchanged.

## Implementation notes

Reuse `inlay_hints::follow` and the `layout::Inlay` path; don't copy them.

Worker notes (T2395):

- **Reused.** `virtual_padding.rs` follows `color_swatches.rs`: offsets carried
  with `inlay_hints::follow`, laid out through the frame's `layout::Inlay`
  list (`virtual_padding::inlays`, extended after the swatches in
  `element.rs`, so at one offset the order is hint, swatch, padding). Caret,
  clicks, vertical motion, copy and find get inlay behaviour from fe-display
  with no new code. A click inside lands at the padding's offset, which is
  both of its edges; the caret there is drawn at its left edge.
- **Pinned header.** `sticky_scroll::pinned` prepends the host's rows as
  scopes `row..=last row` ahead of sticky scroll's own, which it drops when
  `editor.sticky_scroll.enabled` is off. `scopes` and its early returns are
  unchanged. A click goes through the existing band hitboxes and
  `reveal_sticky_header`. The band holds at least the header's rows, even
  over `max_line_count`. Tests read the band through
  `EditorView::drawn_sticky_rows` (doc-hidden, like `drawn_gutter`).
- **Padding in a pinned row.** The band shapes its rows itself, so it puts
  the row's padding in with `ExpandedRow::insert_hints` and splits the runs
  around it with a local `insert_run`
  (`crates/fe-gpui/src/element/sticky_scroll.rs`). That function copies
  fe-display's private `insert_run` (`crates/fe-display/src/layout.rs:2133`),
  and fe-display was outside this card's scope. Follow-up: make fe-display's
  copy `pub` and drop this one.

Worker notes, review round 1 (T2395):

- **Nearer edge (F1).** A click nearer the right edge of padding than its
  left still lands at the padding's offset, and `virtual_padding.rs` notes
  it (`note_padding_edge`, called after `press_proceeds`). Until the caret
  moves or the text changes, the frame draws that caret past the hints at
  its offset (`FrameLayout::caret_bounds_after_hints`, through the existing
  `RowLayout::x_after_hints`). Typing there inserts before the padding,
  which is where the caret then draws. Tests read it with the doc-hidden
  `EditorView::drawn_primary_caret`.
- **Header rows and scopes (F3–F5).** `pinned` no longer feeds the header
  rows to `fe_display::sticky_rows` as scopes. `header_rows` pins each row
  once it has scrolled under its slot and keeps it there to the text's end,
  never pushed up. Sticky scroll's scopes go through `sticky_rows` with the
  view's top moved below the pinned rows, so a scope above the header
  stacks under it. A scope headed on a header row is dropped as a
  duplicate. `max_line_count` caps the whole band, header rows first.
- **Long pinned rows (F2).** The slice is chosen in the index's
  coordinates, with the view's edges moved left past the padding before
  them, as the text area's `shape_long` does with its hints
  (`crates/fe-display/src/layout.rs`, `unspan`). Its `start_x` then moves
  right past that padding. The local `unpad` is a small version of that
  closure, which lives inside fe-display's layout and isn't callable.
- **Copies still open (F6).** `insert_run`
  (`crates/fe-gpui/src/element/sticky_scroll.rs:840`) still copies
  `crates/fe-display/src/layout.rs:2133`. Building the runs with the
  padding already in `ExpandedRow` would avoid it, but then a span's
  underline or strike would run across the padding. Follow-up: make
  fe-display's `insert_run` `pub` (and `unspan` a function) and use them
  here. The tests' own command helper is gone: they press keys with
  `fe_test_support::press`.

### Worker notes, review round 2 (T2395)

- **Edges per caret (F1, F7).** `Padding` now keeps an edge, `Left` or
  `Right`, for each caret a press or drag left at padding
  (`note_padding_edge`, called after `press_proceeds` and after a drag in
  `on_mouse_move`). Both edges come from the padding's own geometry
  (`FrameLayout::padding_span`: the right edge is past the hints and
  swatches there, via `RowLayout::x_after_hints`, and the left edge is its
  columns of spaces before that). So a left-half click after a hint or
  swatch draws at the padding's left edge, not before the hint. A press
  left of the padding, on the hint, records nothing. An alt-click keeps the
  other carets' edges. The edges are cleared, whatever the frame timing,
  on every key (the editor's `capture_key_down`) and every `RunCommand`.
  They are ignored while composing, so the composition's caret replaces the
  primary caret where it is laid out. A changed text version or a caret
  that's gone also drops them. Tests read the painted carets:
  `presented_caret` for one caret, and the new doc-hidden
  `EditorView::drawn_bar_carets` (what the bar-caret paint loop drew) for
  several. `drawn_primary_caret` is gone.
- **Long pinned rows (F2).** `padded_slice` (sticky_scroll.rs) wraps
  `widened_slice`. The view goes in as drawn, padding included. It is
  unpadded for the index, and each shape's width is measured without the
  padding inside the slice, ends included, as `in_range` inserts it. So
  `widened_slice`'s coverage checks compare like with like, and `start_x`
  then moves past the padding before the slice.
  `a_long_row_with_padding_drawn_narrower_than_indexed_is_widened_to_reach_the_view`
  extends the existing widening test in `element/sticky_scroll_tests.rs`
  (that module's own test file, outside the listed files).
- **Dedup (F3).** A sticky scroll scope is dropped only when a header row
  pinned in this frame heads it, not when it is anywhere in the configured
  range. Just before row 10 scrolls off, it stays pinned as an ordinary
  scope under row 0.
- **Copies still open (F6), unchanged.** `insert_run`
  (`crates/fe-gpui/src/element/sticky_scroll.rs:863`) copies
  `crates/fe-display/src/layout.rs:2133`, and `unpad` (`:846`) is a small
  version of `shape_long`'s `unspan` closure (`layout.rs:1557`). Both shared
  homes are in fe-display, outside this task's files. The lead deferred F6
  as a follow-up in round 2 (layout.rs is out of scope). The follow-up is
  to make `insert_run` `pub` and `unspan` a function, and use them here.
