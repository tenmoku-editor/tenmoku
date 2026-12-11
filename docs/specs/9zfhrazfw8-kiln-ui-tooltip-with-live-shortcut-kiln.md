---
task_uid: "01m9kq15rpa2egjb9zfhrazfw8"
task: "T529"
rev: 1
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "kiln-ui `tests::tooltip_text` passes, including `live_shortcut_is_read_when_the_tooltip_shows`, `live_shortcut_reports_the_shown_text`, `live_shortcut_without_a_key_shows_the_label`"
    required: true
    manual: false
  - id: "C2"
    text: "`name_tooltip` is gone (`rg -n name_tooltip kiln/crates` finds nothing); IconButton, ToggleButton and Scrubber call `tooltip_with_shortcut`, and kiln-ui tests pass unchanged"
    required: true
    manual: false
  - id: "C3"
    text: "The three kiln-shell dock.rs tooltips call `tooltip_with_live_shortcut`; kiln-shell tests (dock, dock_rail_actions, workspace_chrome `last_tooltip` checks) pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "`rg -n \"Tooltip::new\" kiln/crates --glob \"!**/tests/**\" --glob \"!**/examples/**\"` finds only kiln-ui/src/tooltip.rs; vet passes (clippy -p kiln-ui -p kiln-shell --all-targets -D warnings)"
    required: true
    manual: false
---

# kiln-ui tooltip_with_live_shortcut: kiln's shortcut tooltips (name_tooltip, the three dock rail/header buttons) stop building a UiTheme (T2165 follow-up) (Mac T2480)

Follow-up to T2165 (landed 2993d346b; its decision file lists these copies under Implementation notes). Reuse audit 2026-11-26 § 7.

## Problem

T2165 added kiln-ui `tooltip_text` and `tooltip_with_shortcut` (`kiln/crates/kiln-ui/src/tooltip.rs`) and moved the text-only callers onto them. The callers that show a key still build a `UiTheme` (ignored by `Tooltip::new`'s deprecated `_theme` argument) and hand-roll the closure:

- `kiln/crates/kiln-ui/src/controls.rs:76-84` `name_tooltip(name, shortcut)` is an exact copy of `tooltip_with_shortcut`. Callers: `icon_button.rs:150`, `toggle_button.rs:158`, `scrubber.rs:354`.
- `kiln/crates/kiln-shell/src/dock.rs:1555, 1844, 1882` look the key up **when the tooltip shows** (`Self::shortcut(&contexts, command, cx)`, `KeyHints`), then record `tooltip.text()` into `drawn.tooltip` (read by `DockDrawn::last_tooltip`, used by kiln-shell and fe-workbench tests).

`tooltip_with_shortcut` takes a fixed shortcut at build time and has no way to report the shown text, so the dock sites (and six fe-* sites, next card) can't use it as is.

## Change

1. `kiln/crates/kiln-ui/src/tooltip.rs`: add and re-export (`lib.rs`)

   ```rust
   pub fn tooltip_with_live_shortcut<S: Into<SharedString>>(
       text: impl Into<SharedString>,
       shortcut: impl Fn(&App) -> Option<S> + 'static,
       shown: impl Fn(String) + 'static,
   ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static
   ```

   Each time the tooltip shows it calls `shortcut(cx)`, builds the `Tooltip`, passes `Tooltip::text()` to `shown`, and returns the view. No `UiTheme`. Callers with nothing to record pass `|_| {}`. Same closure type as `tooltip_text`, so it works with GPUI `.tooltip(…)`, `IconButton::tooltip` and `RailButton::tooltip`.
2. `controls.rs`: delete `name_tooltip`; `icon_button.rs`, `toggle_button.rs`, `scrubber.rs` call `crate::tooltip_with_shortcut` directly.
3. `kiln-shell/src/dock.rs`: the three sites call `kiln_ui::tooltip_with_live_shortcut(title.clone(), move |cx| <existing lookup>, move |text| { last_tooltip.replace(Some(text)); })`.
4. Tests, added to T2165's `kiln/crates/kiln-ui/src/tests/tooltip_text.rs` (reuse its `shown` helper; no new module, so `tests/mod.rs` stays untouched): `live_shortcut_is_read_when_the_tooltip_shows` (change what the closure returns between build and show), `live_shortcut_reports_the_shown_text` (`shown` gets `"Search ⇧⌘F"`), `live_shortcut_without_a_key_shows_the_label`.

Leave `Tooltip::new`'s signature, the gallery example (`kiln/crates/kiln/examples/gallery/pages/chrome.rs`) and `kiln-ui/tests/l10n.rs` alone.

## Rules

Behaviour of every migrated tooltip is unchanged. Do not widen --scope; if a file outside it is needed, stop and respec. kiln clippy needs `--workspace` (or `-p`). In `## Implementation notes` name what you reused and extended.

## Implementation notes

- Added `tooltip_with_live_shortcut` beside `tooltip_with_shortcut` in kiln-ui `tooltip.rs`; it builds `Tooltip` directly, no `UiTheme`.
- Reused `tooltip_with_shortcut` for IconButton, ToggleButton, Scrubber and Button (`controls.rs`, a fourth `name_tooltip` caller); deleted `name_tooltip`. Reused the `shown` helper in `tests/tooltip_text.rs`.
- The three dock.rs sites use `tooltip_with_live_shortcut`.
