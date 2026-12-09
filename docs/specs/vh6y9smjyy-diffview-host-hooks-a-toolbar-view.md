---
task_uid: "01m9dwtfc1jtrg9xvh6y9smjyy"
task: "T885"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui test toolbar_draws_above_the_headers passes: a 30 px toolbar moves the side headers down 30 px; set_toolbar(None) moves them back"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test set_title_renames_one_side passes: the left header changes, the right header and tab_title don't"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui test keys_work_with_the_toolbar_focused passes"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-gpui passes with the existing diff view tests unchanged"
    required: true
    manual: false
---

# DiffView host hooks: a toolbar view across the top above the side headers, and side titles a host can change (Mac T2431)

# DiffView host hooks: a toolbar row above the sides and settable side titles

Part 2 of the file timeline (design-timeline.md). The Timeline tab is a
`DiffView` (so every diff command and the workbench's active-diff lookups keep
working) with the scrubber strip across its top and a left side whose title
changes as the handle moves. `DiffView` has neither: its titles are fixed at
`new` and its layout is header row then sides. This card adds both hooks; no
caller uses them yet, so nothing visible changes.

## What to build

In `crates/fe-gpui/src/diff_view.rs`:

- `pub fn set_toolbar(&mut self, toolbar: Option<AnyView>, cx: &mut Context<Self>)`:
  a host view drawn full width between the tab's top and the side headers row
  (in `render`, a `flex_none` child before the header row), with no border of its
  own; `None` removes it. It doesn't take focus from the sides; it is in the diff
  view's key context, so `DiffView` keys work while it's focused.
- `pub fn set_title(&mut self, side: Side, title: impl Into<SharedString>, cx)`:
  replaces that side's header title (`titles[ix]`) and notifies; `tab_title` /
  `window_title` are unchanged (they name the file).
- `pub fn toolbar(&self) -> Option<&AnyView>` for tests and hosts.

## Files

- `crates/fe-gpui/src/diff_view.rs`
- `crates/fe-gpui/src/diff_view_toolbar_tests.rs` (new, declared with `#[path]`
  as the other `diff_view_*_tests.rs` are)

## Precedent

T546 (e26ce867b): a `DiffView` layout change (inline hides the left header) with
its own `#[path]` tests module.

## Reuse

The existing header row and `render` layout; no second header implementation.

## Tests (`crates/fe-gpui/src/diff_view_toolbar_tests.rs`)

- `toolbar_draws_above_the_headers`: a diff view with a toolbar view of a 30 px
  div: the side headers' top is 30 px lower than without; `set_toolbar(None)`
  moves them back.
- `set_title_renames_one_side`: `set_title(Side::Left, "3 days ago")` changes the
  left header's text and leaves the right's and `tab_title` alone.
- `keys_work_with_the_toolbar_focused`: with a focusable toolbar view focused,
  `diff.next_change` still moves to the next hunk.

`cargo nextest run -p fe-gpui` passes with the existing diff view tests unchanged.

## Implementation notes

- Reused the existing header closure and `render` layout; added only a toolbar child and debug selectors.
- `tab_title` now reads `tab_titles` (the titles given at `new`) so `set_title` leaves it alone.
- `bind_f7` in `diff_view_toolbar_tests.rs` copies `bind_navigation` (`diff_view_tests.rs`, `diff_view_change_buttons_tests.rs`); the shared home (a test-support module) is outside this card's scope. A follow-up could factor it out.
