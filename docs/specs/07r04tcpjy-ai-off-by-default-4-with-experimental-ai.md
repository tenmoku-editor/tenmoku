---
task_uid: "01ma5pedq85x07as07r04tcpjy"
task: "T2603"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "With AI off the palette lists no AI command in the editor, Problems panel or terminal, and still lists ai.changes_accept_all and search.ask_codebase: tests::ai_off_surfaces::an_ai_off_palette_lists_no_ai_command"
    required: true
    manual: false
  - id: "C2"
    text: "No Ask item in the editor menu, no Ask/Explain buttons in Problems or Runs, no send control on a failed terminal block, no Draft from diff button: tests::ai_off_surfaces::an_ai_off_editor_menu_has_no_ask_item, tests::ai_off_surfaces::ai_off_problems_and_runs_have_no_ask_buttons, tests::ai_off_surfaces::an_ai_off_terminal_draws_no_send_control_on_a_failed_block, tests::ai_off_surfaces::an_ai_off_commit_box_has_no_draft_button"
    required: true
    manual: false
  - id: "C3"
    text: "Key-run agent.new_terminal, ai.inline_edit and git.draft_commit_message show the AI-off notice and start nothing: tests::ai_off_surfaces::ai_off_key_runs_say_ai_is_off"
    required: true
    manual: false
  - id: "C4"
    text: "The Settings tab has no chat or agents section with AI off, and keeps experimental: tests::ai_off_surfaces::the_ai_off_settings_tab_has_no_chat_or_agents_section"
    required: true
    manual: false
  - id: "C5"
    text: "AI on, every surface is as today; the context pins follow: tests::ai_off_surfaces::an_ai_on_window_still_offers_them, moved_commands_keep_their_ids_titles_and_contexts"
    required: true
    manual: false
---

# AI off by default 4: with experimental.ai off the other AI commands, buttons and items are gone (inline edit, Show AI Changes, Ask About Selection/Line, Problems/Runs/terminal agent asks, Draft from diff, agent lane commands) and the Settings tab hides [chat] and [agents]

# AI off by default 4: with `experimental.ai` off, the other AI commands, buttons and menu items are gone: Inline Edit, Show AI Changes, Ask About Selection/Line, the Problems, Runs and terminal agent asks, Draft from diff, the agent lane commands, and the Settings tab's [chat] and [agents]

## Problem

Card 2 hides the Chat and Agents panels and their own commands. These
still offer AI in an AI-off window:

- **Commands** whose context doesn't mention AI:
  `ai.inline_edit` `editor` (crates/fe-workbench/src/workbench_commands.rs:2455),
  `ai.show_changes` (:1158), `chat.review_latest_changes` (:1170),
  `ai.changes_revert` "Revert AI Turn" (:1195),
  `agent.new_terminal` (:2803), `agent.review_lane` (:2813),
  `agent.update_lane` (:2823), `git.draft_commit_message` (:572), all in
  Workbench's block; `agent.show_audit_log` (crates/fe-workbench/src/agent_audit.rs:496,
  :500); `agent.diff_lane_file` (crates/fe-workbench/src/lane_diff.rs:35, :39);
  `runs.ask_agent_about_failure` (crates/fe-workbench/src/test_run_view.rs:97,
  :105); `problems.ask_agent` and `problems.explain` (`problems_panel`,
  crates/fe-workbench/src/problems_detail.rs:154, :170, :179);
  `terminal.send_block_to_agent` (`terminal`,
  crates/fe-workbench/src/terminal_panel.rs:147, :151).
- **Buttons and menu items**: the Problems detail's Ask an agent and Explain
  (problems_detail.rs:695-724, `ASK_SELECTOR`/`EXPLAIN_SELECTOR` :65, :68);
  the Runs view's Ask an agent (test_run_view.rs:1296-1305); the terminal's
  "Send to an agent" control on a failed block's prompt line
  (`block_controls`, terminal_panel.rs:1612-1645); the commit box's Draft
  from diff (`render_draft_button`, crates/fe-workbench/src/git_panel.rs:2524,
  :2702); the editor menu's Ask Agent About Selection / This Line
  (crates/fe-workbench/src/editor_menu/context.rs:61-64).
- **Settings tab**: `rows` (crates/fe-workbench/src/settings_editor.rs:1066)
  lists every group, `chat` among `SECTION_ORDER` (:163), and `agents`.
- **Key-run paths**: `agent.new_terminal` refuses only in a remote window
  (`new_agent_terminal`, terminal_panel.rs:163); `ai.inline_edit` without a
  chat panel says it needs an API key (crates/fe-workbench/src/inline_edit.rs:157);
  Draft from diff says it needs the chat's key (git_commit.rs:459-470).

## Change

- **Contexts.** Each command above gains `&& ai` (`editor && ai`,
  `workbench && ai`, `problems_panel && ai`, `terminal && ai`), per command
  where its block's context is shared (test_run_view.rs:97 also has
  `runs.rerun_failed`; problems_detail.rs:154 `problems.apply_fix`). kiln
  matches the flag in any frame, so `editor && ai` holds under the
  workbench root (card 2).
- **Kept** for LSP refactor previews (`Origin::Lsp`): `ai.changes_accept_all`
  and `ai.changes_reject_all` (they decide a preview,
  ai_changes_panel.rs:1427), `ai.changes_next_file`/`previous_file`
  (`ai_changes` context) and the `ai_changes.*` panel commands. Kept too:
  `search.ask_codebase` (`workbench && !remote`, :1032; local BM25).
- **Drawn controls** consult `ai_features::enabled(cx)`: the Problems and
  Runs ask buttons, the terminal's send control (`block_controls` returns
  none), Draft from diff, and the editor menu's Ask item are left out.
- **Key-run refusals**: with AI off, `new_agent_terminal`, `inline_edit`'s
  start and `draft_commit_message` (git_commit.rs:474) show card 2's AI-off
  notice instead of the key message, and start nothing.
- **Settings tab**: with AI off, `rows` leaves out the entries and groups
  under `chat` and `agents`, searched or not. `[experimental]` stays.
- **Pins**: `typed_command_ids_tests.rs` pins the contexts of
  `ai.show_changes` (:192), `chat.review_latest_changes` (:194),
  `ai.changes_revert` (:208), `ai.inline_edit` (:323) and
  `terminal.send_block_to_agent` (:529); update them.

## Tests

New crates/fe-workbench/src/tests/ai_off_surfaces.rs, using card 2's
`tests::ai_off_window::opened_ai_off` and `tests::remote_no_ai::palette_ids`:

- `an_ai_off_palette_lists_no_ai_command`: with the editor focused, and
  with the Problems panel and the terminal focused, none of the ids above;
  `ai.changes_accept_all`, `search.ask_codebase` still listed.
- `an_ai_off_editor_menu_has_no_ask_item`: with and without a selection.
- `ai_off_problems_and_runs_have_no_ask_buttons`: no `ASK_SELECTOR`,
  `EXPLAIN_SELECTOR` or Runs ask-agent selector drawn.
- `an_ai_off_terminal_draws_no_send_control_on_a_failed_block`.
- `an_ai_off_commit_box_has_no_draft_button`.
- `ai_off_key_runs_say_ai_is_off`: `agent.new_terminal`, `ai.inline_edit`
  and `git.draft_commit_message` run as a key would show the AI-off notice
  and open no lane, input or draft.
- `the_ai_off_settings_tab_has_no_chat_or_agents_section`: and
  `[experimental]` is there.
- `an_ai_on_window_still_offers_them`: the same surfaces present.

Updated and passing: `moved_commands_keep_their_ids_titles_and_contexts`
(typed_command_ids_tests.rs:916); unchanged and passing:
the tests in src/tests/terminal_send_to_agent.rs (declared from terminal_panel.rs:2940), inline_edit_tests.rs and tests/draft_commit_message.rs.


## USER decisions (12-18)

1. The `ai` key-context flag means "a local window with AI on", so AI commands disappear from remote windows' palettes too, where today they are listed and then refuse. Accepted.
2. With AI off, a multi-file LSP rename still previews in the AI Changes panel and adds its rail button for that preview. Accepted.
3. `git.draft_commit_message` (the Draft from diff button's command) and `ai.changes_revert` (Revert AI Turn) are hidden with AI off. `ai.changes_accept_all` and `ai.changes_reject_all` stay, because LSP previews use them. Confirmed.

## Implementation notes

- Contexts: every listed command gains `&& ai` per command; the
  `typed_command_ids_tests.rs` pins follow. The kept commands
  (`ai.changes_accept_all`/`reject_all`, `ai.changes_next_file`/`previous_file`,
  `search.ask_codebase`) are untouched.
- Drawn controls read `ai_features::enabled`: the Problems detail's agent row
  is an `Option`, the Runs view's Ask button a `.children(..then(..))`,
  `block_controls` returns none, `render_draft_button` returns
  `Option<Button>`, and the editor menu skips the Ask item.
- Key runs: `new_agent_terminal` (after its remote check), `inline_edit`'s
  start and `draft_commit_message` (first, before focusing the commit box)
  toast card 2's `workbench-dock-ai-off` and return.
- Settings: `settings_editor::rows` takes an `ai` flag and drops entries under
  `AI_SECTIONS` (`chat`, `agents`) from the match set, so their groups have no
  rows and no heading, searched or not.
- Tests: `tests/ai_off_surfaces.rs` reuses `remote_no_ai::palette_ids`,
  `editor_menu::{right_click, titles}`, `tests::{committed_repo, open_trusted,
  run_command_in, toasts}`. It opens a trusted git repository (not card 2's
  `opened_ai_off`, whose folder isn't a repository) so the commit box draws.
- Follow-up (shared helper): `tests::terminal_session` (src/tests/mod.rs) is
  new, a shared copy of the open-session-and-wait helper; the out-of-scope
  copies it can replace are src/tests/terminal_blocks.rs:85 (`written`),
  src/tests/terminal_send_to_agent.rs:78 (`session`) and
  src/tests/terminal_suggestion.rs:79.
