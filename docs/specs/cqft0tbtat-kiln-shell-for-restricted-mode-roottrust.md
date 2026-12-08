---
task_uid: "01m9b64kv2jrbvdacqft0tbtat"
task: "T871"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Tests trust_restricted::restricted_only_while_a_resolved_root_is_untrusted_under_a_trust_file and trust_restricted::the_hook_fires_once_per_flip_including_another_windows_decision pass (cargo nextest run -p kiln-shell): RootTrust::restricted() is false with no root, before the root resolves, with no trust file, and under a Trusted ancestor; true for an undecided or Untrusted root; the TrustHost hook runs once per flip and not at all when a trusted root resolves"
    required: true
    manual: false
  - id: "C2"
    text: "Tests title_bar_ground::a_ground_paints_fill_and_edge_inside_the_bar and title_bar_ground::no_ground_paints_the_chrome_as_before pass: a ground paints its fill and a 1 px edge inside the bar's height, and with none the bar is surface.chrome with no edge"
    required: true
    manual: false
  - id: "C3"
    text: "Test status_item_description::a_described_item_carries_its_description passes: a StatusItem with .description has it on its AccessKit node, one without has none"
    required: true
    manual: false
  - id: "C4"
    text: "kiln-ui tests::icon_stroke passes with shield-alert.svg (stroke-width 1.75, the pinned Lucide commit), listed in both THIRD_PARTY.md files; cargo clippy --workspace --all-targets -- -D warnings (kiln too) and python3 scripts/check_kiln_boundary.py pass"
    required: true
    manual: false
---

# kiln-shell for Restricted Mode: RootTrust::restricted() with a TrustHost flip hook and folder/asking accessors, Shell::set_title_bar_ground, StatusItem::description, and the shield-alert glyph (T2326 part 2) (Mac T2398)

# kiln-shell for Restricted Mode: RootTrust::restricted() with a flip hook, a title bar ground, a status item description, and the shield-alert glyph

Part 2 of 4 of Restricted Mode (split from T2326, sized l). kiln-only
plumbing with defaults that change nothing, so it lands alone; parts 3 and 4
use it from fe-workbench.

## RootTrust::restricted()

In `kiln/crates/kiln-shell/src/trust.rs`, `RootTrust::restricted(&self, cx)`
is true only when all hold:

- there is a root and its canonical path is resolved (before
  `RootTrust::resolve` lands it is false, so a trusted folder never flashes);
- a trust file is set (`set_trust_file`); without one it is false (unit tests,
  every screenshot scene, a kiln host that never turns trust on);
- the root is not `Trusted`: undecided, or decided Untrusted by itself or by
  its nearest decided ancestor.

A provided `TrustHost` method (default no-op, so existing hosts compile),
e.g. `fn restricted_changed(&mut self, restricted: bool, window, cx)`, that
kiln-shell calls whenever `restricted()` flips: on resolve, on `decide` from
this or another window (the `observe_global_in` path in `RootTrust::follow`),
and on a new root. Don't widen `TrustChanged`: its subscribers stop servers
on `TrustChanged(false)`. Also small accessors for part 3: the resolved
folder (path or `LocationKey`) and whether the first-open prompt is asking.

## A title bar ground

`kiln/crates/kiln-shell/src/title_bar.rs` paints `surface.chrome` itself
today (line ~91). Add a per-render ground, e.g.
`Shell::set_title_bar_ground(Rc<dyn Fn(&App) -> Option<TitleBarGround { fill, edge }>>)`
(`shell.rs`), read each render so a theme switch recolours it: the fill is
the bar's ground and the edge a 1 px line drawn inside the bar along its
bottom edge. `None` paints exactly as today.

## A status item description

`StatusItem` (`kiln/crates/kiln-shell/src/status.rs`) has `name` but no
AccessKit description. Add `.description(text)`, set through the `Marked`
wrapper as kiln-ui `States::description`, so part 3's pill can describe
itself. None changes nothing.

## shield-alert

`kiln/crates/kiln-ui/assets/icons/shield-alert.svg` at the pinned Lucide
commit (1.52.0 @ 500620a2e8123f8d1db191538886dc0c223f69a9) with
`stroke-width="1.75"` (`tests::icon_stroke`), an `icons!` variant in
`kiln-ui/src/file_icons.rs`, and both THIRD_PARTY.md file lists (check its
contributors JSON for the Feather/ISC split, as T1516 did).

## Tests (new files; kiln-shell's tests/it.rs lists them itself)

- `kiln/crates/kiln-shell/tests/trust_restricted.rs`: `restricted()` across no
  root, unresolved, no trust file, undecided, Untrusted, ancestor Trusted, and
  a decision from another host on the same folder; the flip hook called once
  per flip and never on a resolve whose result is not restricted.
- `kiln/crates/kiln-shell/tests/title_bar_ground.rs`: a ground paints fill and
  edge inside the bar's height; `None` paints `surface.chrome` with no edge.
- `kiln/crates/kiln-shell/tests/status_item_description.rs`: a described
  item's node carries the description; an item without one has none.

Run `cargo clippy --workspace --all-targets -D warnings` (in kiln too: pass
`--workspace`) and `python3 scripts/check_kiln_boundary.py`.

## Implementation notes

- `RootTrust::restricted(cx)` reads the resolved root, the trust file and the
  store live; `TrustHost::restricted_changed(restricted, window, cx)` (default
  no-op) is called from a private `RootTrust::flip`, which compares against
  the last value told. It runs wherever `changed` runs with a window: the
  `follow` observer (so another window's decision and `set_trust_file` both
  reach it), `resolve_location` (a new root drops back to false until it
  resolves), a resolution landing, and the prompt's answer. `set_trusted` has
  no window and relies on the `follow` observer, as `root_decided` already
  did. `TrustChanged` is unchanged.
- Review round 1 (F1): GPUI tells global observers once per update, so a
  flip undone in the same update was told as neither. Each `RootTrust` now
  holds an `Rc<RefCell<Restriction>>` registered (weakly) in `TrustState`;
  `decide_location` and `set_trust_file` sweep every host's restriction as
  each decision lands, queueing its flips, and `flip` drains them in order
  (then tracks the host's own root). The registry is an `Rc<RefCell<..>>`
  read through `try_global`, never `global_mut`, so registering doesn't
  re-notify the observers. Tested by
  `the_hook_fires_once_per_flip_including_another_windows_decision` deciding
  a folder trusted and untrusted in one update across two windows.
- Accessors for part 3: `RootTrust::folder() -> Option<&LocationKey>` (the
  resolved root) and `RootTrust::asking() -> bool` (the first-open prompt
  shows; the host is notified as it opens and closes).
- `TitleBarGround { fill, edge }` and `TitleBarGroundFn` (an
  `Rc<dyn Fn(&App) -> Option<TitleBarGround>>`) are in `title_bar.rs`,
  exported from `lib.rs` (added to scope by respec). `TitleBar::ground` paints
  the fill in place of `surface.chrome`, and the edge as an absolute 1 px
  child along the bar's bottom, last so it is over the items and moves none
  of them (debug selector `title-bar-edge`). `Shell::set_title_bar_ground`
  stores the function and calls it each render. `Root`'s own title bar is
  untouched.
- `StatusItem::description` goes through the existing `Marked` wrapper as
  kiln-ui `States::description` via `node_with`; a described item with no
  `name` is labelled by its text, so it still gets a node.
- `shield-alert.svg` is Lucide 1.52.0 @ 500620a with `stroke-width` changed to
  1.75; its contributors (mittalyashu, ericfennis, karsa-mistmere, as for
  `shield-check`) make it Lucide-only, so ISC, noted in both THIRD_PARTY.md
  files. `Icon::ShieldAlert` sits beside `ShieldCheck` in `file_icons.rs`.
- Reused: tests/trust.rs's `Scratch`/`scratch` temp-dir helper, made
  `pub(crate)` (tests/trust.rs added to scope) rather than copied; the
  painted-quads approach of tests/theme_follow.rs; kiln-ui's `node_with`
  recorder for the description test.
- Review round 2 (F2): telling a batch of flips was reentrant, so a hook
  that changed the root mid-batch had its flip told ahead of the queued
  ones. `Restriction` now holds a `VecDeque` and a `telling` flag: a nested
  `flip` only tracks (appending), and the outer call pops and tells one at a
  time until the queue is empty. Tested by
  `trust_restricted::a_flip_the_hook_causes_is_told_after_those_queued`,
  which fails on the round-1 code.
