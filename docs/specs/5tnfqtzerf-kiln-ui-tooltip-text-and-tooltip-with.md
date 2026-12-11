---
task_uid: "01m8cvp0dxx0bdv55tnfqtzerf"
task: "T2165"
rev: 2
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui `tests::tooltip_text` passes: `tooltip_text_builds_a_tooltip_with_no_shortcut`, `tooltip_with_shortcut_shows_the_label_then_the_key`, `no_theme_argument_is_needed`"
    required: true
    manual: false
  - id: "C2"
    text: "The text-only sites (the fourteen listed, plus shortcuts_editor.rs, remote_pill.rs, project_panel.rs and recent_picker.rs) call `kiln_ui::tooltip_text` and their existing tests pass unchanged; remote_pill keeps its cfg(test) LAST_TOOLTIP record"
    required: true
    manual: false
  - id: "C3"
    text: "No other text-only copy remains: `rg -n -U 'Tooltip::new\\([^;]{0,120}None::\u003c' crates kiln/crates` finds nothing outside `kiln/crates/kiln-ui/src/tooltip.rs` and its tests (kiln-ui/tests/l10n.rs, Tooltip::new's own en-US test, counts as its tests)"
    required: true
    manual: false
---

# kiln-ui tooltip_text and tooltip_with_shortcut: the text-only Tooltip::new callers stop building a UiTheme (reuse audit 7)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 7 (tooltips); the user approved acting on it. Every file:line below was re-checked on `main`.

# kiln-ui tooltip_text and tooltip_with_shortcut

Each of ~28 call sites builds `.tooltip(move |_, cx| cx.new(|_| Tooltip::new(text.clone(), None::<&str>, &ui)).into())`, and `Tooltip::new`'s third argument (`_theme: &UiTheme`, `kiln/crates/kiln-ui/src/tooltip.rs`) is documented ignored and deprecated, so every caller still builds a `UiTheme` to pass it. `Button::tooltip` and `IconButton::tooltip` take a raw closure.
Text-only sites on main (the ones this card migrates): `crates/fe-gpui/src/view/breakpoints.rs:662`, `crates/fe-workbench/src/commit_diff_view.rs:800`, `debug_panel/rows.rs:992`, `find_bar.rs:1352`, `git_panel.rs:1481,1507,1714,2691`, `problems_detail.rs:688`, `settings_editor.rs:985`, `setup_wizard.rs:1167`, `shortcuts_editor.rs:947`, `kiln/crates/kiln-ui/src/status_bar.rs:320`, `tab_bar.rs:675`.
Not migrated here (they pass a shortcut and are in files other cards hold; list them in the notes for a follow-up): `diff_view.rs:756`, `pane.rs:3237`, `run_widget.rs:780`, `run_widget_debug.rs:211`, `terminal_panel.rs:1466`, `title_bar.rs:425`, `dock.rs:1521,1810,1848`, `controls.rs:81`, `recent_picker.rs:427`, `shortcuts_editor.rs:926`.

## Files
- `kiln/crates/kiln-ui/src/tooltip.rs`, `lib.rs`: `pub fn tooltip_text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static` and `pub fn tooltip_with_shortcut(text, shortcut: Option<impl Into<SharedString>>)` (same closure type, so `.tooltip(tooltip_text(t))` works on any GPUI element and on `Button`/`IconButton`), no theme argument. `Tooltip::new` keeps its signature.
- The text-only sites above call `tooltip_text`.
- Tests: `kiln/crates/kiln-ui/src/tests/tooltip_text.rs` (declared in `tests/mod.rs`).

## Reuse
Extends kiln-ui's `Tooltip`; waits for the KeyHints card (same files: `git_panel.rs`, `problems_detail.rs`, `setup_wizard.rs`) and for T2123 (kiln-ui).

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

- Reused and extended kiln-ui's `Tooltip` (`kiln/crates/kiln-ui/src/tooltip.rs`): `tooltip_text` and `tooltip_with_shortcut` build it directly, with no `UiTheme`; `Tooltip::new` keeps its signature. Both return the closure type GPUI's `.tooltip(…)`, `IconButton::tooltip` and `ActivityRail`'s take.
- Migrated sites (18): `status_bar.rs` (`StatusTooltip` now holds the built `AnyView`), `tab_bar.rs` (`PinnedTip` likewise), `breakpoints.rs` (still builds its label lazily, on show), `commit_diff_view.rs`, `find_bar.rs`, `git_panel.rs` ×4, `problems_detail.rs`, `settings_editor.rs`, `setup_wizard.rs`, `shortcuts_editor.rs` ×2, and, from rev 2, `remote_pill.rs`, `project_panel.rs`, `recent_picker.rs`. `shortcuts_editor.rs:926` and `recent_picker.rs:426` pass no shortcut, though the rev 1 spec listed them with the shortcut sites.
- `remote_pill.rs` still reads the pill's text as the tooltip shows, and still records it in `title_bar::LAST_TOOLTIP` under `cfg(test)`: it records the text it passes to `tooltip_text`, which is what `Tooltip::text()` returned with no shortcut.
- `debug_panel/rows.rs` had its own `tooltip(text)` helper, a copy of `tooltip_text`. It is now `pub(super) use fe_ui::tooltip_text as tooltip;`, because `debug_panel/breakpoints.rs:25` and `debug_panel/console.rs` (out of scope) import it by that name. Follow-up: have them call `fe_ui::tooltip_text` and drop the alias.
- C3's `rg` now finds only `kiln/crates/kiln-ui/tests/l10n.rs:42`, `Tooltip::new`'s own en-US text test (the lead counts it as Tooltip's own test).
- Shortcut copies for a `tooltip_with_shortcut` follow-up: `diff_view.rs:756`, `pane.rs:3237`, `run_widget.rs:780`, `run_widget_debug.rs:208` (a local `tooltip(title, key)` helper, also recording `LAST_TOOLTIP`), `terminal_panel.rs:1466`, `title_bar.rs:425`, `dock.rs:1521,1810,1848`, `controls.rs:81`.
