---
task_uid: "01m9cd90wbyhcewc0sgzkhyyrb"
task: "T2458"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui tests a_peer_caret_and_selection_are_drawn_in_its_colour and a_wrapped_and_folded_peer_selection_matches_the_users_rects pass (tests/peer_cursors.rs): a peer's rects equal the rects the same selection gets as the user's"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui tests peer_cursors_follow_edits and a_stale_version_is_ignored pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui tests the_flag_shows_after_a_move_and_hides_after_three_seconds, the_flag_on_the_first_row_is_drawn_below_it and clicks_pass_through_a_peer_caret pass"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-gpui -p fe-display passes with the existing selection, caret and layout tests unchanged; the selection and caret rect pass is shared with the user's, not copied"
    required: true
    manual: false
---

# fe-gpui: other people's carets and selections drawn in their colours, following edits, with a name flag above each caret for 3 s after it moves and on hover (EditorView::set_peer_cursors) (live pairing 6/8)

# fe-gpui: draw other people's carets and selections in their colours, with a name flag above each caret

Live pairing, phase 1, card 6 of 8 (design `live-pairing/design.md` § 1,
"Other people's cursors"). This card adds the editor primitive only:
`EditorView::set_peer_cursors`. Nothing calls it until card 07, so it lands
with no visible change. It doesn't depend on the other pairing cards and can
start at once.

## API

`crates/fe-gpui/src/view/peer_cursors.rs` (new), state on the view, as
`color_swatches.rs` holds its own (T331):

```rust
pub struct PeerCursor {
    pub id: u64,
    pub name: SharedString,
    pub color: Hsla,
    /// Anchor and head byte offsets at `version`, primary first.
    pub selections: Vec<(usize, usize)>,
}
impl EditorView {
    pub fn set_peer_cursors(&mut self, version: Version, cursors: Vec<PeerCursor>, cx: &mut Context<Self>);
    pub fn clear_peer_cursors(&mut self, cx: &mut Context<Self>);
}
```

- **Version.** A version the buffer doesn't have is ignored, as
  `set_inlay_hints` ignores one. Offsets are anchored when set, and they
  follow later edits (local, sibling-pane and peer edits alike) until the next
  set. Use the buffer's anchors or `inlay_hints::follow` (`inlay_hints.rs:135`),
  whichever `color_swatches` uses. Don't write a third offset follower.
- **A peer's cursor moving** (any head differing from the last set for that
  `id`) restarts that peer's flag timer.

## Drawing

`crates/fe-gpui/src/element/peer_cursors.rs` (new), fed from `element.rs`
in prepaint and paint beside the view's own selections and carets:

- **Selections**: a fill behind the selected text in the peer's colour at
  the alpha the accent's `subtle` uses (`33`, design language `accent.subtle`),
  under the user's own selection. Use the same rects the user's selections
  get. Factor the selection and caret rect pass out of fe-display's
  `lay_out_frame` (`crates/fe-display/src/layout.rs`, the pass that fills
  `Frame::selections` and `Frame::cursors`, ~1690–1790) into a function both
  call, so peers' rects follow wrap, folds, inlays, bidi and blocks exactly
  as the user's do. Don't copy it.
- **Carets**: a bar in the peer's colour, as wide as the user's caret
  (`frame.cursors[..].width`), for every head. They never blink, and are
  hidden in a fold.
- **The name flag**: a pill above the primary caret's row, left edge at the
  caret's x, the name in the UI label type at 11 px, bold, on the peer's
  colour, its text colour the theme's ground. That's how the git log's
  avatar initials are drawn (`fe-workbench/src/git_log.rs:1062`), and the
  design language lists 11 px bold for initials. It shows for 3 s after the
  peer's cursor moves and while the pointer hovers that caret, and fades over
  150 ms (kiln-ui `motion.rs`). On the first visible row it's drawn below
  the row instead, so it's never clipped. It's clamped inside the text area
  horizontally.
- **Hit testing**: peers' carets, selections and flags never take clicks.
  A click there acts as it would without them (except the flag's hover).
- **Accessibility**: none in this card. The participants list (card 07) is
  the accessible surface.

`drawn_peer_cursors()` on the view, a test accessor like
`drawn_row_backgrounds()` (`view.rs:665`), returns each drawn caret,
selection rect and flag with its colour and peer id.

## Files

`crates/fe-gpui/src/view/peer_cursors.rs` (new),
`crates/fe-gpui/src/element/peer_cursors.rs` (new),
`crates/fe-gpui/src/element.rs`, `crates/fe-gpui/src/view.rs`,
`crates/fe-gpui/src/lib.rs`, `crates/fe-display/src/layout.rs`,
`crates/fe-gpui/tests/peer_cursors.rs` (new).

## Reuse

- fe-display's selection and caret rect pass (factored).
- `inlay_hints::follow` or anchors.
- kiln-ui `motion.rs` for the fade.
- The git log avatar's type treatment.
- The `drawn_*` test accessor pattern.

## Precedent

T331 / 42d2e739d, colour swatches: new view state module, `element.rs` and
`view.rs` hooks, and `lib.rs`. T2395's spec is the style model for a fe-gpui
primitive landed before its caller.

## Tests (new file `crates/fe-gpui/tests/peer_cursors.rs`)

A `TestAppContext` window, as `tests/inlay_closing_kind.rs` sets one up:

- `a_peer_caret_and_selection_are_drawn_in_its_colour`: one peer with a
  selection on row 2. `drawn_peer_cursors` has one caret at the head's x and
  one selection rect matching what the same selection drawn as the user's
  would have, in the peer's colour.
- `peer_cursors_follow_edits`: inserting a line above moves the caret down a
  row without a new `set_peer_cursors`.
- `a_stale_version_is_ignored`.
- `the_flag_shows_after_a_move_and_hides_after_three_seconds` (fake clock,
  or the view's timer hook as ghost text's tests drive it), and on hover.
- `the_flag_on_the_first_row_is_drawn_below_it`.
- `clicks_pass_through_a_peer_caret`: a click on a peer's caret puts the
  user's caret there.
- `a_wrapped_and_folded_peer_selection_matches_the_users_rects`.
- `cargo nextest run -p fe-gpui -p fe-display` passes with the existing
  selection, caret and layout tests unchanged.

Mac: run the editor screenshot example with two peers set (a test-only
scene, as the agent lane's audit scene is) and check the flag against
`docs/design-language.md`.

## Implementation notes

- **Shared rect pass.** fe-display's selection and caret pass is now
  `selection_pass` (`crates/fe-display/src/layout.rs`), which `lay_out_frame`
  calls for the view's own selections and `Frame::selection_rects` calls for
  any others, from the laid-out frame's rows, scroll and blocks. Peers' rects
  are that pass's output, so they follow wrap, folds, inlays, bidi and blocks
  as the user's do; a head in a fold gets no caret there, as the user's
  doesn't. The pass returns `SelectionRects { selections, cursors }`; the
  caret rows that make the user's cursor-line bands stay private to the frame.
- **Reused.** `inlay_hints::follow` (as `color_swatches` uses it) carries
  offsets across edits; a selection with an end an edit deleted the text
  strictly around goes until the next set, as a hint or swatch does.
  `fe_ui::Tween` with `MOTION_BASE` (150 ms) fades the flag, as the popover
  fade does; the flag's type is the UI family (`ui_font_family`) at 11 px
  bold in the theme's ground, as the git log's avatar initials. The test
  accessors follow `drawn_annotations`/`drawn_row_backgrounds`:
  `drawn_peer_cursors()` and `drawn_selections()` (the user's laid-out rects,
  which the tests compare against).
- **Flag timer.** A move is a head differing from the head the last set
  for that id *gave* (kept as `Peer::reported`), not from where edits have
  carried it since, so a peer typing at its caret still counts as moving
  (review r1 F1). Each moving peer gets a task on the background executor's
  clock that redraws the view after `FLAG_SHOWS` (3 s), so `advance_clock`
  drives it in tests.
- **Hover.** Reuses `pointer_over_text` (element.rs), the hover popover's
  check: the pointer over the text hitbox, uncovered, and still in the
  window. That limits hover to where carets and flags are drawn (r1 F3).
  The peer under it is noted on mouse moves and also in a `window.defer`
  after each frame, so a caret moving under or away from a still pointer is
  noted too (r1 F2). Listeners are registered only while a peer is drawn or
  hovered. No hitbox is inserted, so clicks reach the text as they would
  without peers.
- **Flag placement.** Above the primary caret's row; below it where above
  would be cut off at the editor's top (the first visible row); clamped to
  the text area across. A name wider than the text area is cut to the
  longest start that fits with `…` after it, and gets no flag if not even
  one character fits (r1 F4).
- **Carried T1894 F1** (fixed): the frame arrow's cut over a breakpoint now
  blends a proposal's removed-rows band (`diff_removed_row`) over the cursor
  line and under the hover tile. Its test is an inline module in
  `element.rs` (`arrow_cut_tests`), since `tests/breakpoint_gutter.rs` is
  outside this card's scope.
