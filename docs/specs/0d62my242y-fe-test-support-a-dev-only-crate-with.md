---
task_uid: "01m8k7hqanrbzbdj0d62my242y"
task: "T425"
rev: 3
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "`cargo nextest run -p fe-test-support` passes: `draw::draw_parks_before_and_after_the_frame`, `draw::draw_frame_draws_without_parking`, `draw::press_draws_after_the_keystrokes`, `draw::type_text_inserts_and_draws` (crates/fe-test-support/tests/draw.rs) and, on Unix, `script::executable_script_is_executable_and_runs`, `script::executable_script_creates_the_parent_directory` (crates/fe-test-support/tests/script.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench's tests pass unchanged in behaviour: `cargo nextest run -p fe-workbench` has the same set of tests and no new failures"
    required: true
    manual: false
  - id: "C3"
    text: "No copy remains in the migrated files: `rg -n -U '^\\s*(pub(\\((crate|super)\\))? )?fn (draw|press|keys|type_text|script)\\((\\w+: \u0026(str|Path), )?(cx: \u0026mut VisualTestContext|\\w+: \u0026Path, \\w+: \u0026str)' crates/fe-workbench/tests crates/fe-workbench/src/tests/mod.rs` finds nothing"
    required: true
    manual: false
---

# fe-test-support: a dev-only crate with draw, press, type_text and executable_script; fe-workbench's test files use it (reuse audit 3) (Mac T2157)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 3; the user approved acting on it. Every file:line below was re-checked on `main`.

# fe-test-support, and fe-workbench's test files on it

fe-workbench's test files declare their own `fn draw(cx: &mut VisualTestContext)`: 241 definitions in fe-workbench (331 across the workspace, 16 distinct bodies; the top four cover 280): `run_until_parked; draw+clear; run_until_parked` x150, `run_until_parked; draw+clear` x89, `draw+clear; run_until_parked` x21, `draw+clear` x20. Plus ~27 `press(keys, cx)` and ~15 `keys(keys, cx)` (`cx.simulate_keystrokes(keys); draw(cx)`), ~8 `type_text`, and `fn script(path, body)` writers (`#!/bin/sh` + `set_permissions(0o755)`), e.g. `dock_focus_tests.rs:63`, `agent_audit_tests.rs:338`, `agent_command_tests.rs:36`. kiln's `TestApp::draw` (`kiln/crates/kiln/src/testing.rs:104`) is the same operation for another type.

## Decision: a dev-only crate, not per-crate modules
`crates/fe-test-support/` (new, `publish = false`, `[dependencies] gpui = { workspace = true, features = ["test-support"] }` and nothing else). Why a crate: the helpers need only `gpui::VisualTestContext`, not fe-gpui, so there is no cycle and fe-gpui, fe-workbench, fe-terminal-view and fastedit can all dev-depend on it; per-crate `tests/mod.rs` helpers (`fe-workbench/src/tests/mod.rs:7-61`) only reach `tests/` submodules, while the 240-odd `*_tests.rs` siblings each re-declare. kiln-* crates keep `kiln::testing` (kiln must not depend on an fe-* crate); the 17 copies there are not in this card.

## Files
- `Cargo.toml` (workspace): `fe-test-support = { path = "crates/fe-test-support" }`; `crates/fe-workbench/Cargo.toml`: it as a dev-dependency.
- `crates/fe-test-support/src/lib.rs`: `draw(cx)` (park, draw and clear, park: the 150-copy shape), `draw_frame(cx)` (draw and clear only), `park_then_draw(cx)`, `draw_then_park(cx)`, `press(keys, cx)` (`simulate_keystrokes` then `draw`), `type_text(text, cx)` (as the existing copies do), and `src/script.rs`: `#[cfg(unix)] executable_script(path, body)` (creates the parent, writes `#!/bin/sh\n{body}\n`, mode 0o755).
- fe-workbench's integration tests (`crates/fe-workbench/tests/*.rs`, the 20 files in scope) and the shared `src/tests/mod.rs` helpers delete their copies of `draw`/`press`/`keys`/`type_text`/`script` and import the shared ones. A file whose body is none of the shared shapes uses the named variant if one matches; if none does it keeps its function under a name that says what it differs in (`draw_twice`), not `draw`. `keys` callers become `press`. The ~240 `src/*_tests.rs` siblings are NOT in this card: they move in later slice cards that follow this one's pattern, so this card's scope stays small enough to run beside other fe-workbench work.
- Left out on purpose, because ready tasks hold them: `command_catalog_tests.rs` (T2013), `task_commands_tests.rs`, `task_run_tests.rs`, `test_commands_tests.rs` (T2116). List them in the notes for a follow-up.
- Tests: `crates/fe-test-support/tests/draw.rs`, `crates/fe-test-support/tests/script.rs`.

This is a mechanical sweep across hundreds of files: run it in a quiet window (every lane's open test file conflicts with it). Follow-up cards move fe-gpui, the script writers in fe-lsp/fe-dap/fe-acp, and fe-terminal-view plus fastedit onto it.

## Reuse
Nothing in `crates/` exists for this (checked: no test-support crate; `fe-project` and `fe-lsp` have `test-support` *features* for fakes, not for GPUI drawing).

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

- New crate `crates/fe-test-support`: `draw`, `draw_frame`, `park_then_draw`,
  `draw_then_park`, `press`, `type_text` and (Unix) `executable_script`, as
  specced, plus one extension: `draw_refreshed` (park, `window.refresh()` then
  draw, park), the shape of `a11y_reach_chrome.rs` and `a11y_reach_panels.rs`
  (two identical copies in scope). The refresh matters: it re-renders cached
  views, so it is not `draw`. Tested in `tests/draw.rs`
  (`draw_refreshed_renders_cached_views_afresh`, and one test each for
  `park_then_draw` / `draw_then_park` beside the criteria's).
- Bodies are the existing copies' bodies: `draw` is kiln's `TestApp::draw`
  (`kiln/crates/kiln/src/testing.rs:104`) for a `VisualTestContext`, without
  its closed-window check; `type_text` is `simulate_input` then `draw`, as in
  `fe-workbench/src/auto_save_tests.rs:108`; `executable_script` is
  `fe-workbench/src/agent_command_tests.rs:36`'s `script`.
- Scope: respecced to add `crates/fe-workbench/tests/update_check_channel.rs`,
  which C3's `rg` matched (it landed after the audit) but the scope left out,
  and again to add `scripts/check-no-gpui.sh`: the gate's no_gpui stage counts
  every crate outside its `UI_CRATES` as core, and fe-test-support needs
  `gpui`, so it is listed there. `docs/embedder-audit.md`'s crate table
  (a dated snapshot) doesn't list it; a dev-only crate isn't an embedder's.
- Migrated: 17 files on `draw`; `a11y_pickers.rs` on `draw` and `press`;
  `find_replace_interrupted.rs` and `palette_ghost_text.rs` on
  `park_then_draw`; `a11y_reach_chrome.rs` and `a11y_reach_panels.rs` on
  `draw_refreshed`. `src/tests/mod.rs` had no copy to remove (its helpers are
  `rooted`, `posix_sh`, `printing_shell`, `slashed`).
- Kept, renamed for what they differ in (no shared shape matches):
  - `draw_twice` in `tests/a11y_announce.rs:74` and
    `tests/update_check_channel.rs:100`: two refreshed frames, now
    `draw_refreshed` twice. A third copy is
    `crates/fe-gpui/src/view/a11y_announce_tests.rs:113`; ten more draw twice
    without the refresh (e.g. `fe-workbench/src/tests/debug_gutter.rs:160`,
    `src/tests/git_sync_ui.rs:164`, `src/plugin_manage_tests.rs:376`). A
    follow-up could make `draw_twice` shared if a slice card finds enough of
    one shape.
  - `press_and_release` in `tests/a11y_reach_chrome.rs:72` (a key at a time,
    each followed by its key-up and a refreshed draw).
  - `press_each` in `tests/a11y_reach_panels.rs:105` (a key at a time, a
    refreshed draw after each).
  - `dispatch_key` in `tests/harpoon_supersede.rs:52` (one keystroke through
    `window.dispatch_keystroke`, no park or draw).
  - `press(key, times, cx)` in `tests/start_page_selection_and_recents.rs:78`
    stays: a different signature C3 doesn't match; it now calls the shared
    `draw`.
- Not migrated, held by ready tasks (follow-up): `fe-workbench/src/command_catalog_tests.rs:166`
  (T2013), `src/task_commands_tests.rs:92`, `src/task_run_tests.rs:56`,
  `src/test_commands_tests.rs:650` (T2116). The ~240 `src/*_tests.rs`
  siblings are the later slice cards'.
