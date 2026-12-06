---
task_uid: "01m7aznpt6n4465qtcbgr3q4m1"
task: "T1793"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "New test file `crates/fe-workbench/src/chat_agent_tests.rs` covers the header choice, routing sends, the § 4 states, the first-open notice, and the picker driving config options"
    required: true
    manual: false
  - id: "C2"
    text: "New test file `crates/fe-chat/tests/acp_store.rs` covers the `kind: \"acp\"` record"
    required: true
    manual: false
---

# The Agent choice in the chat header, ACP transcripts and kind "acp" chat persistence with session/load resume (AI agents AG12, T1779)

# The Agent choice in the chat header, ACP transcripts and kind "acp" chat persistence with session/load resume (AI agents AG12, T1779)

Source: `docs/decisions/50t8wt9we2-ai-agents.md` § 13, card **AG12** — T1779's decision record (AI agents: Claude Agent over ACP, a tool loop for the API chat, permissions and review), approved by the lead with round-4 findings F6–F11 carried into card criteria (§ 14). Read the record's sections the card cites before starting.

Linux-OK: the card can be built and tested on Linux (§ 13; no card in the plan is Mac-only).

## The card, verbatim from § 13

**AG12. The Agent choice, ACP transcripts and persistence.** Size **m**.
Deps: AG9, AG10, AG11, T604. Linux-OK. **[chat_panel.rs]**

- Files:
  - `crates/fe-workbench/src/chat_panel.rs` (the header choice, routing
    sends, the § 4 states, the first-open notice, the picker driving config
    options);
  - `crates/fe-chat/src/store.rs` (the `kind: "acp"` record);
  - `crates/fe-workbench/src/acp_transcript.rs` (new: `AcpEvent`s converted
    into AG9's row types, so fe-chat-view never depends on fe-acp);
  - `crates/fe-chat-view/src/view.rs` (a transcript of rows with no API
    history behind it, for Claude Agent chats);
  - `crates/fe-workbench/src/lib.rs`;
  - `crates/fe-workbench/l10n/en-US/chat.ftl`.
- New test files: `crates/fe-workbench/src/chat_agent_tests.rs` and
  `crates/fe-chat/tests/acp_store.rs`.

## § 12 Workbench tests, verbatim

### Workbench tests

Workbench tests use GPUI's test platform, and Linux temp folders (`.txt` and
`.go` files, not `.rs`, so no language server starts).

## § 5 Chat panel and agents, verbatim

## 5. Chat panel and agents

### The Agent choice

- **Where.** A control in the chat header, beside History and New Chat:
  **Claude (API key)** or **Claude Agent**. New chats default to the last one
  used in the window. Claude Agent appears only in trusted git folders.
- **Fixed per chat.** A chat's agent is set at its first send and never
  changes; New Chat switches.
- **Separate histories.** The two keep separate API histories. Nothing moves
  between them, so neither prefix is edited.

### How ACP updates render in fe-chat-view

They reuse the tool loop's rows (§ 6, card AG9):

| Update | Rendered as |
|---|---|
| `agent_message_chunk` | Reply text, as an API reply's text |
| `agent_thought_chunk` | A collapsed "Thinking" block |
| `tool_call` / `tool_call_update` | A tool row: kind icon, title, status (pending, running, done, failed), and its locations as file links into the lane's worktree, shown root-relative. A `Diff` shows as a compact read-only diff under the row; it is information, and the review is the lane's (§ 8). Execute rows show their output when the update carries it. |
| `plan` | A checklist block, updated in place |
| `current_mode_update`, `config_option_update` | The header picker's state |
| `session_info_update` | The chat's title |
| `available_commands_update`, `usage_update`, `notice`, compaction and subagent updates, unknown variants | Ignored, with a debug log. Slash commands and usage are out of scope (§ 14). |

- **Permission requests** render as a row in the transcript (§ 7).

### Persistence and resume

- **Where.** A Claude Agent chat is saved in the same place as API chats:
  `<state_dir>/chats/<layout_key(root)>/<id>.json`, 0600, written after each
  finished turn by `chat_store_worker`.
- **What.** A new `kind: "acp"` record holds: the agent id, the ACP session
  id, the lane number, the worktree path, the title, and the rendered
  transcript.
  - Existing files have no `kind` and load as API chats.
  - History lists both kinds.
- **Reopening** shows the saved transcript at once, then `session/load`s it.
  The adapter's replay replaces the transcript when it finishes.
- **When the session can't be loaded** (Claude Code's transcript is gone, or
  the lane was cleared), the saved transcript stays, read-only, with "This
  Claude Agent session can't be resumed."
- **Untrusted folders** never have Claude Agent chats (§ 9), so there is
  nothing to keep memory-only.

### The model and effort picker (T604)

- **For Claude Agent, the picker lists what the adapter offers,** not
  `chat_models::KNOWN`:
  - the `model` config option's values;
  - the `effort` option's (category `thought_level`);
  - and a mode row limited to `default`, `acceptEdits` and `plan` (§ 3).
- A pick sends `session/set_config_option { configId, value }` (or
  `session/set_mode` for the mode).
- `config_option_update` and `current_mode_update` keep the header in step.
- A pick applies from the next prompt. Claude Code keeps its own history, so
  Tenmoku has no append-only concern here.

**Decision:**

- an Agent choice in the header, fixed per chat;
- ACP updates rendered with the tool loop's rows;
- `kind: "acp"` chat records resumed with `session/load`;
- the picker driven by the adapter's config options.

## Plan-wide rules, verbatim from § 13

Cards are size **s** or **m**. Scopes are exact files, and tests are in new
files. "Linux-OK" means the card can be built and tested on Linux. Marks:

- **[chat_panel.rs]** touches `crates/fe-workbench/src/chat_panel.rs`;
- **[settings.rs]** touches `crates/fe-config/src/settings.rs`;
- **[Cargo deps]** adds Cargo dependencies, and needs the `deny.toml`
  licence check.

Cards that touch T604's files depend on **T604** (the picker card).

New fe-workbench modules are declared from `crates/fe-workbench/src/lib.rs`,
not from `chat_panel.rs`. Each card's tests are declared from its own new
module.

Order: wave 1 in parallel; then AG7, AG8 and AG9; then AG10. AG11 waits for
its lanes cards, then AG12 and AG13 follow.

- **Mac-only cards:** none. Every card is Linux-OK.
- **Mac check:** the sandbox's macOS path (Seatbelt) is checked in the
  manual smoke run on a Mac.

T604 in the record is Mac T1780 (the model and effort picker), already on main.

## Scope beyond the card's file list

- `crates/fe-workbench/l10n-allow.toml`: the `all = true` literal lint.

## Notes

- § 13 gives AG12 no separate Tests list; the criteria are the card's file descriptions.

## Implementation notes

**Design.** A Claude Agent chat is a *hosted* `ChatView` (`ChatView::hosted`):
the same `Conversation` display as an API chat, but no provider and no
request ever built. A send emits `ChatViewEvent::PromptRequested`; the
panel opens the chat's session in the window's `AcpHost` (first send) and
prompts it. `acp_transcript.rs` is the one path from `AcpEvent`s to what
shows, live and on reopen: chunks become `ChatEvent`s the view streams
(`ChatView::apply_reply`), tool calls and plans become AG9 `ToolRow`s and
`PlanEntry`s, `session_info_update` the title, config/mode updates the
header picker. § 4 states show in place of the composer's send
(`ChatView::block_send`, actions emit `ChatViewEvent::BlockedAction`); a
refused prompt goes back in the composer. Records are `ChatRecord::Acp`
through the same worker, compare-and-swap on the revision as API chats.
Reopening from History shows the saved transcript at once, read-only
("Resuming…"), then `AcpHost::resume_chat` loads the session in its saved
lane; the replay, buffered meanwhile, replaces the transcript. A lane that
is no longer the chat's leaves it read-only with "This Claude Agent session
can't be resumed."

**Choices made in scope.**

- Opening a window doesn't restore a Claude Agent chat as its newest:
  reopening one starts Claude Code, so it waits for History.
- The picker button reads "Claude Agent" until the session's options come.
- The header's picker and Agent choice share the room left, each ending in
  an ellipsis when narrow (the picker alone had it before).
- Stop while a turn is under way shows "Stopping the Claude Agent turn…"
  in place of the send until the prompt's response (or, if the session was
  still opening, the opening) ends the turn; the draft is kept.
- Retry re-validates: a refused resume resumes again; a chat with no
  session opens one (`AcpHost::start_chat`); a chat with one has the adapter
  spawned if gone and Claude Code's settings checked again for every open
  session (`AcpHost::recheck`, through fe-acp's `settings_changed`). The
  state stays until that passes.

**Round 2 (review yxxkw3).**

- F1: the panel tracks the turn under way (`AgentTurn`: its view index and
  whether Stop was pressed). Updates and asks land in that turn; no other
  send goes until it ended; a turn stopped while its session opened never
  sends its prompt. Tests: `stop_while_the_session_opens_never_sends_the_prompt`,
  `after_stop_no_send_goes_until_the_cancellation_ends_the_turn` (the fake's
  new `cancel_gate` holds the cancelled turn's response).
- F2: the host keeps the spawn's incoming receiver shared between its pump
  and `AcpHost::deliver`, which drains it before a load's end (resume and a
  turn's reload) and before a prompt's end is told, so every update before
  a response is handled first. Test:
  `updates_land_before_the_turn_or_the_load_ends_with_the_pump_held` (fails
  without the barrier).
- F3: each shown Claude Agent chat has an epoch; every answer (opening,
  prompt, resume, Retry, picks) lands only in the chat showing it, and a pick's
  only if it's the latest. The resume's transcript replacement runs in the
  resume's own update (no deferral), so sending stays blocked until it's done.
  Test: `a_resume_that_ends_after_another_chat_shows_leaves_it_be`.
- F4: deleting the shown Claude Agent chat discards it (session closed, not
  saved) and forgets its acknowledged record. Test:
  `a_deleted_agent_chat_is_not_saved_again` (fails without the fix).
- F5: hosted views draw no Apply on their code blocks (`reply_element` and
  `code_header` take `can_apply`, false for a hosted view; reply.rs added to
  scope for it) and no Review Changes, and the panel ignores
  `ApplyBlock`/`ReviewChanges` from a Claude Agent chat. Test:
  `a_hosted_replys_code_blocks_are_not_applied` (fails with Apply drawn).
- F6: during a resume, title, options and mode updates apply at once; during
  a turn's reload the host drops only the replayed history. Tests:
  `an_empty_replay_replaces_the_saved_transcript_and_its_title_applies`,
  `a_reload_keeps_the_transcript_and_takes_the_title`.
- F7: every successful load replaces the transcript, an empty replay too
  (same test).
- F8: Retry re-validates (above). Tests: `retry_checks_loosened_settings_again`,
  and `a_refused_send_shows_the_state_in_place_of_the_send`.
- F9: `every_state_shows_in_place_of_the_send_with_its_details_and_actions`
  covers all nine § 4 states (text, details, buttons, Copy Command's
  command, nothing sent); the resume test gates `session/load` and checks
  the saved transcript shows and sends are blocked meanwhile.
- F10: recorded below.

**Round 3 (review 60pjvs).**

- F1: the state in place of the send (`AgentChat::state`) is apart from
  the turn under way: with no state, a stopped turn still ending shows
  Stopping; with one, it shows, and sends stay blocked either way. Retry
  does nothing while an opening, a turn or a check is under way, so it never
  replaces its task. Test: `retry_after_stop_waits_for_the_cancellation`.
- F2: a connection's end drains what it sent to its chats before the spawn
  is invalidated. Test:
  `the_last_updates_before_the_connection_ends_land_with_the_pump_held`
  (the end is driven by a test hook, `AcpHost::end_connection`, so it
  comes before the prompt's own barrier; fails without the drain).
- F11: loads of a session are serialized: a load records its opening's
  serial (`Loading`), a later load of the session waits until the earlier
  one is over (its undo awaits `session/close`), its replay reaches the chat
  only while its load is the chat's opening, and only its own entry is
  removed. A chat closed with its turn still ending is opened again once
  it's gone and its session closed (`Chat::retired`), not refused. Tests:
  `a_chat_reopened_while_its_session_loads_takes_the_second_load`,
  `a_chat_reopened_while_its_turn_ends_resumes_after_it`.
- F12: option picks and mode picks are sequenced apart, so each kind's
  latest answer lands. Test: `overlapping_option_and_mode_picks_both_land`
  (the fake's new `config_gate` and `mode_gate`).
- F13: one cutoff: once a turn ended (Stop), the transcript keeps no more of
  its text or thinking, as the view shows none. Test:
  `chunks_after_stop_are_neither_shown_nor_saved` (the fake's new
  `after_cancel`).

**Round 4 (review fkx4hb).**

- F11: every close of a session the host made stays in `AcpHost::closing`
  until `session/close` is answered, registered in the same update that
  ends the chat or the obsolete load, and every load of a saved session
  waits for it as well as for an earlier load. Tests:
  `a_chat_reopened_while_an_undone_loads_close_is_answered_loads_after_it`,
  `a_chat_reopened_while_its_cancelled_turns_close_is_answered_loads_after_it`,
  `a_chat_reopened_while_its_close_is_answered_loads_after_it` (the fake's
  new `close_gate`; each fails without the registry).
- F14: a pick's answer lands unless a later pick of its kind already
  landed, so a later pick that's refused leaves the earlier answer to land.
  Test: `a_late_pick_lands_after_a_later_one_is_refused` (the fake's new
  `refused_values`).

**Reused.** `ChatView`'s `Conversation` display and AG9 tool/plan/permission
rows; `chat_store_worker` saves and `SaveState`; `write_notice_seen` for
`chats/agent-notice-seen`; `chat_apply::locate` for links into the lane's
worktree; the picker's heading and current-mark pattern. Tests reuse
`lane_record_tests::{setup, run}`, `tests::{committed_repo, open_root,
settings_file}`, and the fake agent in-process over `Channel::duplex()` as
fe-acp's own tests run it (no process, no re-exec).

**Copies to share (follow-up).** `acp_host_tests.rs` is outside this card's
scope and its helpers are private to its `process` module, so
`chat_agent_tests.rs` repeats five small ones: `until`
(chat_agent_tests.rs:167 / acp_host_tests.rs:545), `landing` (706 / 558),
`wait` (716 / 568), `recorded` (137 / 593), `asking` (726 / 623); its
`environment` repeats the `Environment` in `launcher` (acp_host_tests.rs:467).
A shared `acp_test_support` module would hold them. `crates/fe-chat/tests/acp_store.rs:16`'s `scratch` repeats
`crates/fe-chat/tests/store.rs:9`'s with its own directory prefix; the two
are separate test binaries, so sharing it needs a `tests/support` module
(outside scope), with the prefix as a parameter. The fake is included
twice by `#[path]` (`clippy::duplicate_mod` allowed on the second) for the
same reason.

**Carried findings (T1792).**

- F5: fixed. The host's cached settings are unknown (`None`) while a load is
  in flight and after one fails, so the next turn loads again itself, where
  Stop and close stop it; and `prompt_or_stop` ends a stopped turn that
  fe-acp hasn't admitted yet instead of polling its internal reload on.
  Tests: `a_turn_stopped_after_a_failed_reload_and_a_revert_never_prompts`,
  `a_chat_closed_after_a_failed_reload_and_a_revert_never_prompts` (both
  fail without the fix).
- F17: fixed (an Abandoned lane is reopened before `TurnStarted`). Not
  tested: it needs the adapter process to crash, which only
  `acp_host_tests.rs`'s process fake can do, outside this scope.
- F18: fixed. `send` says whether the choice or `Cancelled` went; one
  `settle` sends, downgrades a fallback to Cancelled, and records the line
  once. A request queued and cancelled, one for an unknown session, and an
  answer not offered are each recorded as cancelled. Test:
  `cancelled_permission_answers_are_audited_once_as_cancelled`.
- F19: the fake gives sessions distinct ids and per-session cwd. Test:
  `two_chats_share_one_adapter_in_their_own_sessions_and_lanes`.
- F20: fixed (the git check comes before the launch). Test:
  `a_folder_outside_git_is_refused_before_the_adapter_launches`.
