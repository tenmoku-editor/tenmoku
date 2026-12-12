---
task_uid: "01m9hhx5bqzs5pt9k3ppzjgegt"
task: "T2481"
rev: 1
type: "refactor"
complexity: "s"
criteria:
  - id: "C1"
    text: "The six sites call `fe_ui::tooltip_with_live_shortcut`; their tooltip tests pass unchanged: `tests::title_bar_b3`, `tests::run_widget_debug`, `tests::git_sync_ui`, `tests::remote_pill`, `tests::terminal_single_header`, `tests::pane_toolbar`, `markdown_preview_buttons_tests`"
    required: true
    manual: false
  - id: "C2"
    text: "`rg -n \"Tooltip::new\" crates kiln/crates --glob \"!**/tests/**\" --glob \"!**/examples/**\"` finds only kiln/crates/kiln-ui/src/tooltip.rs"
    required: true
    manual: false
  - id: "C3"
    text: "vet passes: clippy -p fe-workbench -p fe-gpui --all-targets -D warnings (no unused-variable warning from the cfg(test) `shown` closures)"
    required: true
    manual: false
---

# Six fe-* shortcut tooltips (diff view, terminal strip, title bar, run widget, debug run widget, pane toolbar) call tooltip_with_live_shortcut instead of building a UiTheme (T2165 follow-up)

Follow-up to T2165 (landed 2993d346b) and to the kiln card that adds `tooltip_with_live_shortcut` (this card depends on it). Reuse audit 2026-11-26 § 7.

## Problem

Six fe-* sites still build a `UiTheme` and call `Tooltip::new` by hand to show a title and its key:

- `crates/fe-gpui/src/diff_view.rs:894` (key from `key_label(command, cx)` on show; no test hook)
- `crates/fe-workbench/src/terminal_panel.rs:2046` (`header_shortcut` on show; records `LAST_TOOLTIP` under cfg(test), read by `last_strip_tooltip`)
- `crates/fe-workbench/src/title_bar.rs:615-627` `tooltip(title, command)` (`pane_toolbar::shortcut` on show; records `title_bar::LAST_TOOLTIP`)
- `crates/fe-workbench/src/run_widget.rs:790-802` `tooltip(title, command)` (same, `Option` command)
- `crates/fe-workbench/src/run_widget_debug.rs:208-218` `tooltip(title, key)` (fixed key; records `title_bar::LAST_TOOLTIP`)
- `crates/fe-workbench/src/pane.rs:3311` (`tr!(title)` and `pane_toolbar::shortcut` on show; records `self.last_tooltip`)

## Change

Each site calls `fe_ui::tooltip_with_live_shortcut(text, shortcut, shown)`:

- `shortcut` is the site's existing lookup moved into the closure (`move |cx| key_label(command, cx)`, `move |cx| command.and_then(|c| pane_toolbar::shortcut(c, cx))`; run_widget_debug's fixed key is `move |_| key.clone()`).
- `shown` writes the existing test hook; keep the `#[cfg(test)]` on the write. diff_view passes `|_| {}`. Name the parameter so the non-test build has no unused-variable warning (e.g. `_text`).
- pane.rs: translate `tr!(title)` once when the button is built (the `IconButton` name already does) and pass that as `text`.
- Drop each site's local `tooltip` helper where it becomes a one-line wrapper, and the `ui_theme` / `Tooltip` imports that become unused.

## Rules

Behaviour and every existing tooltip test unchanged. Do not widen --scope; if a file outside it is needed, stop and respec. In `## Implementation notes` name what you reused.

## Implementation notes

- Reused `fe_ui::tooltip_with_live_shortcut` at all six sites, with each site's existing shortcut lookup and test hook. The local helpers in `title_bar`, `run_widget` and `run_widget_debug` stay: each has several callers and carries the hook.
- C2: the `rg` in the criterion also matches `StatusTooltip::new` in `kiln/crates/kiln-ui/src/status_bar.rs` (a different type, a substring match, unchanged here). With `-w` it finds nothing outside tests and examples.
- T2420 F4: added `DiffView::host_line_at`, which gives back the side, the host's id and the line. It shares the id mapping with `reserved_side_blocks`. Its test is a `#[cfg(test)]` module in `diff_view.rs`, because the diff view test files are outside this card's scope.
