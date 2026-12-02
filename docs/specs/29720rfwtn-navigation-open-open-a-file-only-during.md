---
task_uid: "01m71szvcp107ac429720rfwtn"
task: "T1712"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`navigation.open` works only during a call that delivers a user action; one per action; the path is mapped back through P6's mapping, canonicalized, and must lie inside a trusted root that the plugin's fs grant reaches."
    required: true
    manual: false
  - id: "C2"
    text: "New tests in crates/fe-plugin/tests/navigation.rs: `open_allowed_in_panel_activated_call`, `open_allowed_in_user_command`, `open_denied_in_event_handler`, `open_denied_in_a_job`, `second_open_in_same_action_denied`, `open_outside_roots_denied`, `open_symlink_out_of_root_denied`."
    required: true
    manual: false
  - id: "C3"
    text: "The bridge test in crates/fe-workbench/src/plugin_bridge_tests.rs `bridge_open_focuses_the_tab` shows the file opens in the window of the root."
    required: true
    manual: false
---

# navigation.open: open a file only during a user-action call, inside trusted roots (A8, 4.2)

# navigation.open: open a file only during a user-action call, inside trusted roots (A8, 4.2)

Draft id A8 of the plugins stage 3 plan (docs/decisions/dqsjfernkt-plugins-stage-3.md, section 6). The design is approved by the user (2026-11-09); questions Q1 to Q7 follow the design's proposals.

Section 4.2 navigation. Root context: containment is checked after canonicalization against the roots of that window.

Read the design sections named above before starting. Do not widen --scope; if a file outside it is needed, stop and say so.

## Implementation notes

### Host wiring (`plugin_host.rs`)

- The editor world is linked twice: fe-plugin's `add_to_linker`, and the host's own `linker`
  in `plugin_host.rs`. Both need each import.
- A `run-command` that `dispatch` makes is a user's act if its invocation's actor is the user,
  or it is the plugin's own from the mouse (its status item's click). `on-event` is one for
  `Activated` and `Submitted`. A worker store takes `navigation::State::worker`.
- `plugin_host_tests::only_a_users_act_lets_a_plugin_open_a_file` runs both through the host.
  A command's call runs on the test thread (the test dispatcher's background task), so it
  can't wait for the main thread: the test has the command's `open` refused for its range,
  which comes after the act is admitted. The panel events open the files.

### Review round 1

- F2 (fixed): a range over rows waits on the pane it opened in, for that open's serial, and
  is selected in the editor it revealed unless the caret has moved. Test:
  `bridge_open_keeps_a_later_selection_over_a_pending_range`.
- F1 (fixed): `navigation::UserAct` is one act's single open, shared by clones.
  `PluginPanel::press` makes one and hands it to the queued `activated` event
  (`PanelEvents::push_acting`) and the button command's dispatch
  (`plugin_host::dispatch_sharing`); `open` spends it in whichever call asks first. Tests:
  `second_open_in_same_action_denied`, and `one_press_of_a_button_opens_one_place`, in which
  both handlers call `open` (the command's with a backwards range, which is refused only
  once its act is admitted: its call runs on the test's thread and can't open).
- Reused in that test: `NAVIGATOR`, `start`, `until`, `running` and `answered` from
  `plugin_host_tests.rs`, now `pub(crate)`.

### For a follow-up

- An `open` whose root closed or lost its trust between the check and the jump is refused
  with the bridge's "the window closed". A message of its own needs a key in
  `l10n/en-US/extensions.ftl`.
- `extend` in `plugin_bridge.rs` waits for a pane's open to land with the same checks as
  `lsp_links.rs`'s `try_land_link_column` (`open_serial`, `is_opening`, `revealed`, the
  selection unmoved). A shared "when this open lands" helper in `pane.rs` would serve both.
- `dispatch` still takes the `panels.reveal` ticket whatever the invocation's actor, unlike
  `navigation.open`'s mark (`users_act`).

### Reused

`kiln_plugin::paths::to_host_within` (P6's mapping and lexical containment), the bridge's
`Buffers::on_main` handoff, `plugin_host::open_roots`, `Workbench::push_history`,
`Pane::open_at` with `Reveal`, and `EditorView::select_and_reveal`. The host test extends
`plugin_host_tests.rs`'s `start`, `Plugins::install`/`grant`, `until` and `logged`; its guest
repeats the events and panel-handler WAT of `commands.wat` and `plugin_panel_tests.rs`'s
`TODOS`, as each WAT fixture is a whole component.
