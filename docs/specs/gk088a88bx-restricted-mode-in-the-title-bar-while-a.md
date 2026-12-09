---
task_uid: "01m8tfjzc5svsntzgk088a88bx"
task: "T2326"
rev: 6
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Test tests::restricted_title_bar::an_untrusted_folder_tints_the_bar passes (cargo nextest run -p fe-workbench): with a trust file and the root decided Untrusted, the title bar's ground is restricted.ground with the restricted.border edge and the title-restricted chip shows the shield-alert glyph and Restricted Mode after the project widget (after the remote pill when there is one); after Trust This Folder, here or in a second window, the next frame has no chip or edge and the ground is surface.chrome"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::restricted_title_bar::trusted_and_unresolved_bars_draw_as_before passes: a trusted root, a root before it resolves, no root and no trust file draw no chip or edge and no reserved space (the title bar's children and bounds match the trusted case)"
    required: true
    manual: false
  - id: "C3"
    text: "Tests tests::restricted_title_bar::the_chip_is_named_described_and_runs_manage_trust and tests::restricted_title_bar::a_narrow_bar_keeps_the_chip pass: the chip is a button named Restricted Mode described with the root's path, a keyboard tab stop that runs workbench.manage_trust on Enter and on click; in a narrow window the project and branch names ellipsize while the chip keeps its full width inside the bar"
    required: true
    manual: false
  - id: "C4"
    text: "Manual (screenshots, macOS): cargo run -p fe-workbench --example screenshots and cargo run -p fe-gpui --example screenshots pass with every existing golden byte-identical; the new restricted_mode_dark.png (Yohen) and restricted_mode_light.png (Hakuji), from restricted_scene.rs run last, show the tinted bar with its edge, the chip after the project widget, the pill and the root-row shield"
    required: true
    manual: false
---

# Restricted Mode in the title bar: while a window's folder isn't trusted, a warning-tinted band with an edge line and a Restricted Mode chip after the project widget, with dark and light goldens (T2326 part 4)

# Restricted Mode in the title bar: a warning-tinted band with an edge and a Restricted Mode chip, and its screenshots

Part 4 of 4 of Restricted Mode (T2326 was split at size l). User request
(12-02): "a striking visual indicator when a folder isn't trusted". Parts 1-3
(dependencies) add the `restricted` tokens, kiln-shell's
`RootTrust::restricted()`, flip hook and `Shell::set_title_bar_ground`, the
shield-alert glyph, and in fe-workbench the status pill, the tree marker,
`workbench.manage_trust` and the strings. This card adds the title bar's
part, where Tenmoku draws its own bar (the macOS unified bar, and every
screenshot scene), and the goldens.

## What it looks like

The design rule is shape plus text, never hue alone. Nothing animates and
nothing moves: no height change, no layout shift, no reserved space when
trusted. It shows exactly while `RootTrust::restricted()` is true.

1. **Band.** The whole 38 px bar's ground becomes `restricted.ground`, with a
   1 px `restricted.border` line inside the bar along its bottom edge, through
   `Shell::set_title_bar_ground` (set once from fe-workbench, reading the
   window's restricted state each render, so a theme switch recolours it).
2. **Chip**, in the left slot right after the project widget (after T2055's
   remote pill when there is one) and before the branch widget, in
   `crates/fe-workbench/src/title_bar.rs`. Styled like the agents chip
   (`title_bar.rs` `chip`): 24 px tall, 8 px side padding, 4 px radius, 12 px
   text. It holds the 14 px shield-alert glyph in `restricted.icon`, then
   "Restricted Mode" in `restricted.text`, inside a 1 px `restricted.border`
   outline, with a `state.hover` fill while hovered. `flex_none`: in a narrow
   bar the project name and branch ellipsize first. A click runs
   `workbench.manage_trust`; its tooltip and AccessKit description are part
   3's detail text (reuse its `chrome.ftl` strings, add only what is new). A
   keyboard tab stop that acts on Enter/Space and rings only from the
   keyboard, as T1518's controls do.

## Screenshots

- **Unchanged, byte for byte:** every existing fe-workbench golden (each
  draws the title bar; no scene sets a trust file), fe-gpui's goldens, and
  kiln's gallery goldens.
- **New:** `examples/screenshots/restricted_scene.rs` renders the demo
  workbench (title bar on, `src/main.rs` open) with a trust file in the
  isolated dir and the fixture root decided Untrusted before it opens, so no
  prompt shows: Yohen to `golden/restricted_mode_dark.png`, Hakuji to
  `golden/restricted_mode_light.png`. It runs **last** in `main.rs`, because
  `set_trust_file` can't be undone in-process.
- Run `cargo run -p fe-workbench --example screenshots` and
  `cargo run -p fe-gpui --example screenshots`; UPDATE rewrites every golden,
  so `git checkout` the ones that didn't really change.

## Tests

New file `crates/fe-workbench/src/tests/restricted_title_bar.rs`, declared in
`src/tests/mod.rs` (part 3's `restricted_mode.rs` stays as it is).

Platform: **Mac**. The new goldens are macOS-only, so this is not linux-ok.

## Out of scope

- The native window title on Linux and Windows (no "[Restricted Mode]").
- T2206 (rainbow variables) touches every theme file and doesn't list
  `kohiki.toml`; part 1 sets Kohiki's `[restricted]`.

## Lead decision on review F1 (rev 5, 12-09)

Narrow bar with the run widget: take option (1), label first. Add a third kiln-shell `TitleBarItems` slot, `right_yields`, drawn before the right items, `flex_shrink` + `min_w_0`, the only part of the right that gives way. The run widget's label goes there; play, debug, search and settings stay fixed. The two struct literals in kiln/crates/kiln-shell/tests/title_bar.rs take `..Default::default()`. Order of yielding: run label, then project and branch names, then the chip, which never clips (C3 needs only that the names ellipsize and the chip stays whole). `tests::title_bar::shows_the_root_name` must pass again at 300 px. Record the label-first order in Implementation notes.

## Lead decision on review F2 (rev 6, 12-09)

Long remote host label: take option (a). crates/fe-workbench/src/remote_pill.rs is in scope: its root div and Button (remote_pill.rs:537 and :561) go from `flex_none` to `flex_shrink(1.)` + `min_w_0`, so the host label ellipsizes (the kiln Button label already truncates) and gives way with the project name, before the chip. Extend `the_chip_follows_the_remote_pill` with a long host at ~460 px, asserting the chip is whole inside the left slot.

## Implementation notes

- **Reused:** the chip is kiln-ui's `Button` (ghost, `focus_handle`,
  `after_icon` for the shield, caller styles for the 24 px / 8 px / 4 px
  metrics and the `restricted` colours), so it gets T1518's tab stop,
  Enter/Space keyboard click, keyboard-only focus ring and no
  focus-on-click. Its description is GPUI's `aria_description`. The band is
  kiln-shell's `TitleBarGround` through `Shell::set_title_bar_ground`. The
  label and detail are part 3's `trust::Restricted::label`/`detail`
  (no new strings), and the root comes from the new
  `Workbench::restricted_root`, which `show_restricted` now uses too (and
  notifies the workbench, so the bar redraws on a flip).
- The chip's focus handle is kept by the title bar's slots
  (`title_bar::slots`), so the chip keeps focus across frames; tests read it
  from `title_bar::RESTRICTED_DRAWN` with the drawn icon and description,
  since a kiln `Button` records no description in `fe_ui::nodes`.
- `title_bar::State` is unchanged (its literal in `title_bar_icons.rs` is
  outside the scope): the restricted root is passed to `left_with` beside
  it. `title_bar::items_for` builds the bar for a fixed state, for the
  narrow-bar test (an untrusted root has no branch widget, as git doesn't
  read it).
- **Out of scope, one line:** the comparing run's scene chain is in
  `examples/screenshots/scenes.rs` (`scenes::main`), not `main.rs`, so
  `restricted_scene::check` is chained there, last; `main.rs` declares the
  module and documents it.
- C1's "after the remote pill" case is its own test,
  `tests::restricted_title_bar::the_chip_follows_the_remote_pill` (unix),
  as a remote window needs its own app setup.
- **Review F1 (rev 3/4), the run widget in a narrow bar.** kiln-shell's
  `TitleBarItems` gains a third slot, `right_yields`, drawn right before
  `right`. In a narrow bar it gives way first, down to nothing: it has a
  shrink weight of 1e6, its label ellipsizes, and it clips whatever is
  left, with 4 px of padding for a focus ring that it takes back with as
  much negative margin, and its padding as its least width. Then the left
  items give way. The `right` items never do, as before the card. The run
  widget puts its label in `right_yields`, and its play and debug buttons
  (or a debug session's element), then search and settings, in `right`.
  `RunWidget::element` is built once a frame: the label's slot leaves the
  rest for the right slot. Kiln builds the slots left to right, so the
  title bar's drawn record keeps its order. Spacing and every golden are
  unchanged.
- The order is the task's label first, then the names, then never the chip.
  This is the reverse of rev 3's "label after the names", for two reasons.
  First, Taffy can't floor a slot at its fixed items: a truncating label's
  min-content is its full text, whatever its basis or grow. Second, a right
  slot with `min_w_0` pushed settings out of a 300 px bar
  (`tests::title_bar::shows_the_root_name`). A right slot that grows would
  eat the empty strip that drags the window (`drag_and_double_click`).
  `a_narrow_bar_keeps_the_chip` pins this order on a real window with a long
  task: at 640 px the project keeps its width while the label shrinks. At
  500 and 420 px the label is gone, the project ellipsizes, and the chip,
  play and settings keep their size in view. kiln-shell's
  `the_right_yields_give_way_first_then_the_left_never_the_right` pins the
  slot itself.
- **Review F2 (rev 6), a long remote host.** The remote pill's root div
  and its `Button` (`remote_pill.rs`) go from `flex_none` to
  `flex_shrink(1.)` + `min_w_0`. The host's name ellipsizes, as the kiln
  `Button` label truncates, and gives way with the project's name, before
  the chip. `the_chip_follows_the_remote_pill` now runs on a long host:
  at 460 px the pill is narrower and the chip is whole inside the left
  slot. Without the change, the test fails.
