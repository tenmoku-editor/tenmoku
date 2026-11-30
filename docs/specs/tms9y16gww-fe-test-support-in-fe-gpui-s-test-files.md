---
task_uid: "01m8k7hvcxvnvw0ptms9y16gww"
task: "T426"
rev: 3
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui's tests pass with the same set of tests: `cargo nextest run -p fe-gpui`"
    required: true
    manual: false
  - id: "C2"
    text: "No copy remains: `rg -n -U '^\\s*(pub(\\((crate|super)\\))? )?fn (draw|press|keys|type_text)\\((\\w+: \u0026str, )?cx: \u0026mut VisualTestContext' crates/fe-gpui` finds nothing"
    required: true
    manual: false
  - id: "C3"
    text: "`crates/fe-gpui/Cargo.toml` lists `fe-test-support` under `[dev-dependencies]` only: `cargo tree -p fe-gpui -e normal | rg fe-test-support` finds nothing"
    required: true
    manual: false
---

# fe-test-support in fe-gpui's test files: draw, press and type_text replace the per-file copies (reuse audit 3) (Mac T2158)

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), § 3; the user approved acting on it. Every file:line below was re-checked on `main`.

# fe-test-support in fe-gpui

The shared crate from the fe-workbench card (`crates/fe-test-support`: `draw`, `draw_frame`, `park_then_draw`, `draw_then_park`, `press`, `type_text`, `executable_script`) replaces the per-file copies in fe-gpui's tests: 58 files define `draw(cx: &mut VisualTestContext)` and some define `press`/`keys`, e.g. `multi_cursor_tests.rs:104`. The 65 files in scope are every file `git grep -l` finds on main.

## Files
- `crates/fe-gpui/Cargo.toml`: dev-dependency on `fe-test-support`.
- Each listed test file deletes its copy and imports the shared one. A body that matches none of the shared shapes keeps a function named for what differs, not `draw`. `keys` callers become `press`.
- Mechanical, test-only; touch nothing but the helper declarations, their imports and `keys` -> `press` renames.

## Reuse
Uses fe-test-support as it is. If a shape is missing there, extend that crate in a scope-add (it is the shared home), do not keep a copy.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Implementation notes

- Reused fe-test-support as it is (`crates/fe-test-support/src/lib.rs`):
  `draw`, `draw_frame`, `park_then_draw`, `draw_then_park` and
  `draw_refreshed`. Nothing was added to it. `press` and `type_text` have no
  users here (see `keys` below).
- Each copy was mapped by its body, so no site draws more or less than before:
  - `park_then_draw` (park, frame): 23 copies, e.g. `color_swatches_tests.rs`,
    `view.rs`'s `wrap_reserve_tests` and `gutter_tests`, and
    `minimap_marks_tests.rs`'s `draw` over its own `frame`.
  - `draw_frame` (a frame only): 21 copies, e.g. `rulers_tests.rs`,
    `element.rs`'s `current_match_limit_tests`, `minimap_marks_tests.rs`'s
    `frame`, and `sticky_scroll_click_tests.rs`'s `draw_before_parse` (its
    one caller keeps the comment on why nothing may run around the frame).
  - `draw_then_park` (frame, park): 16 copies, e.g. the `diff_view*_tests.rs`.
  - `draw` (park, frame, park): `context_menu_more_tests.rs`,
    `tests/annotations_b3.rs`.
- `keys` (and `quick_scope_tests.rs`'s `press`) did not become `press`, against
  the spec's "keys callers become press": their body is
  `cx.simulate_keystrokes(keys); cx.run_until_parked();`, and gpui's
  `VisualTestContext::simulate_keystrokes` already runs the background
  executor until parked (gpui-pre 0.3.9 `src/app/test_context.rs:617,913`), so
  each was `simulate_keystrokes` and nothing else. The shared `press` adds a
  `draw`, which would change what those tests see; `quick_scope_tests.rs`
  said so of its own (`No explicit draw: a key has to ask for the frame
  itself`). Callers now call `cx.simulate_keystrokes(..)`: `save_reason_tests`,
  `signature_help_tests`, `view/completion_tests` (and its children
  `keyword_menu_tests`, `completion_commit_tests`, `completion_command_tests`,
  plus the uses in `ghost_text_key_tests::completion_tab_wins` and
  `proposal_command_tests::accepting_inside_a_completion_word_refreshes_the_menu`),
  `multi_cursor_tests`, `primary_reveal_tests`, `element/quick_scope_tests`.
- Kept, renamed for what they differ in (no shared shape matches):
  - `draw_then_keystrokes` in `view/ghost_text_key_tests.rs` and
    `view/proposal_command_tests.rs` (a frame, then the keys, no frame after).
    Two identical copies; a shared home would be fe-test-support if a third
    turns up.
  - `keystrokes_then_frame` in `tests/non_latin_text.rs` (the keys, then a
    frame, without the trailing park `press` has).
  - `draw_twice` in `view/a11y_announce_tests.rs` (two `draw_refreshed`s), the
    third copy beside fe-workbench's `tests/a11y_announce.rs:74` and
    `tests/update_check_channel.rs:100`. Making it shared means touching
    fe-workbench, outside this card: a follow-up can move all three into
    fe-test-support.
  - `draw_three_times` in `tests/markup_styles.rs` (three `park_then_draw`s).
  - `dispatch_key` in `tests/completion_auto_trigger.rs` (one keystroke through
    `dispatch_keystroke`, nothing run after), named as in fe-workbench's
    `tests/harpoon_supersede.rs`.
- Scope: respecced twice. First to add `src/element.rs`, `src/view.rs` and
  `src/view/context_menu_more_tests.rs`, which C2's `rg` matches (inline test
  modules, and a file newer than the audit). Then to add `Cargo.lock` (fe-gpui's
  new dev-dependency) and the child test modules that imported or called a
  removed helper through `super`: `element/sticky_scroll_settings_tests.rs`,
  `hex_viewer/{find,inspector,pane_item,value_tip}_tests.rs`,
  `view/ghost_text_tests/oversized_cluster_tests.rs`,
  `view/{keyword_menu,completion_commit,completion_command}_tests.rs`,
  `diff_view_language_tests.rs` and `view/find_tests/scroll_tests.rs`. They
  only change imports and the helper's name at their calls.
- Left alone: helpers with another signature, which C2 doesn't match and which
  do more than draw, e.g. `element/jump_style_tests.rs:46`
  (`draw(view, cx) -> f32`), `vim/scroll_tests.rs`'s `draw`,
  `view/proposal_accept_tests.rs:140` (`press` clicks a hunk's button), and
  `tests/completion_auto_trigger.rs`'s `Editor::keys` method.
