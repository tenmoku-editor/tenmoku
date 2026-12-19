---
task_uid: "01ma5rn77vvctdysdadmdybkhs"
task: "T564"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "With AI off, opening a window and running every AI command id runs no preflight and reads no API key: tests::ai_off_background::an_ai_off_app_runs_no_preflight_and_reads_no_key"
    required: true
    manual: false
  - id: "C2"
    text: "Nothing is created under the state dir's lanes, agents or chats (no lanes.lock), and existing lane records and chats are left as they were: tests::ai_off_background::an_ai_off_app_creates_nothing_under_lanes_agents_or_chats, tests::ai_off_background::an_ai_off_app_leaves_old_lane_records_and_chats_alone"
    required: true
    manual: false
  - id: "C3"
    text: "No chat provider and no AcpHost is made: tests::ai_off_background::an_ai_off_app_makes_no_provider_and_no_acp_host"
    required: true
    manual: false
  - id: "C4"
    text: "A multi-file LSP rename still previews in the AI Changes panel and applies with AI off: tests::ai_off_background::a_multi_file_rename_still_previews_with_ai_off"
    required: true
    manual: false
  - id: "C5"
    text: "AI on, a window still claims its lanes: tests::ai_off_background::an_ai_on_window_still_claims_its_lanes"
    required: true
    manual: false
---

# AI off by default 5: with experimental.ai off no chat preflight, API key read, chat store, audit log, lane record claim (lanes.json, lanes.lock), Anthropic or ACP traffic starts; LSP multi-file rename previews still work (Mac T2604)

# AI off by default 5: with `experimental.ai` off, nothing AI starts in the background: no chat preflight, no API key read, no chat store or audit log, no lane record claimed, no Anthropic or ACP traffic; LSP rename previews still work

## Problem

Card 2 stops making the Chat and Agents panels, which removes most AI
background work, since it hangs off the panel:

- the key read (`ChatPanel::reload_key`, crates/fe-workbench/src/chat_panel.rs:1905,
  through `KeySource`, :182) runs from the panel's first draw,
  `chat_panel::provider` (:3766, the commit box at
  crates/fe-workbench/src/git_commit.rs:243 and inline edit) and
  `Workbench::ask_agent` (crates/fe-workbench/src/agent_actions.rs:161), each
  through `dock.chat()`, so `None` reads nothing;
- the chat store (`chat_store_worker`, `<state_dir>/chats`, chat_panel.rs:258),
  the Anthropic provider (chat_panel.rs:1967) and the ACP host
  (`AcpHost::of`, only from chat_panel.rs:2495) are the panel's;
- the agent audit log (`<state_dir>/agents/…/audit.jsonl`,
  crates/fe-workbench/src/agent_audit.rs:75) is written by agent tools in a
  chat turn;
- the chat preflight that runs `claude` (`PreflightRunner`,
  crates/fe-workbench/src/chat_onboarding.rs:65-98) starts when a
  `ChatView` is made (`chat_onboarding::init`, :181).

Two paths don't hang off the panel:

- **The lane record.** `lane_record::init` (crates/fe-workbench/src/lane_record.rs:1210,
  called from lib.rs:550) observes every new `Workbench` and claims its
  root's lanes (`claim_lanes`, :1278): `<state_dir>/lanes/<key>/lanes.lock`
  and `lanes.json` (:78, :80, :103), and it re-claims on re-root, close and
  trust changes.
- **`chat.setup`** (crates/fe-workbench/src/chat_setup_command.rs:17, :23)
  is an app-level action (:28) that calls `ChatOnboarding::of` (:64), which
  starts the preflight, panel or not.

## Change

- `lane_record::init` registers nothing for a workbench when
  `ai_features::enabled(cx)` is false: no claim, no record writes, no trust
  observer. The in-memory `LaneStore` (workbench.rs:666) stays, empty.
  Existing records and chats on disk are left alone.
- `chat.setup`: context `workbench && ai`; its handler shows card 2's AI-off
  notice with AI off and makes no `ChatOnboarding`.
- No change is needed in chat_onboarding.rs, agent_audit.rs or acp_host.rs
  beyond what the tests need to observe (a `#[cfg(test)]` reader of
  whether any `AcpHost` exists, acp_host.rs:282).

## Tests

New crates/fe-workbench/src/tests/ai_off_background.rs, using card 2's
`tests::ai_off_window::opened_ai_off`. Each sets `LaneStateDir`
(lane_record.rs:87) and `ChatStateDir` (chat_panel.rs:219) to a temp dir, a
counting `PreflightRunner`, a `KeySource` whose store counts reads, and a
`TestProviders` factory (chat_panel.rs:405) that counts providers made, then
opens an AI-off window and runs every AI command id from cards 2-4 as a key
would (`chat.open`, `chat.setup`, `chat.ask_about_selection`,
`ai.inline_edit`, `git.draft_commit_message`, `problems.ask_agent`,
`runs.ask_agent_about_failure`, `terminal.send_block_to_agent`,
`agent.new_terminal`, `agent.show_panel`), re-roots the window and trusts
the folder:

- `an_ai_off_app_runs_no_preflight_and_reads_no_key`: zero preflights, zero
  key-store reads.
- `an_ai_off_app_creates_nothing_under_lanes_agents_or_chats`: the state dir
  has no `lanes`, `agents` or `chats` entry, and no `lanes.lock`.
- `an_ai_off_app_makes_no_provider_and_no_acp_host`: no provider made, no
  `AcpHost`.
- `an_ai_off_app_leaves_old_lane_records_and_chats_alone`: files placed
  under `lanes/` and `chats/` beforehand are byte-identical after.
- `a_multi_file_rename_still_previews_with_ai_off`: as
  `a_rename_across_files_waits_in_the_panel`
  (crates/fe-workbench/src/refactor_preview_view_tests.rs:302) with AI off:
  the AI Changes panel shows "Rename foo to bar: 2 files, 3 edits" and Apply
  applies. Reuse that file's `setup` (:75), `rename` (:118) and `previewing`
  (:141) by making them `pub(crate)` (and its `#[path]` module at
  refactor_preview_view.rs:818); don't copy them.
- `an_ai_on_window_still_claims_its_lanes`: the same window with AI on
  writes `lanes.lock`, as today.


## USER decisions (12-18)

1. The `ai` key-context flag means "a local window with AI on", so AI commands disappear from remote windows' palettes too, where today they are listed and then refuse. Accepted.
2. With AI off, a multi-file LSP rename still previews in the AI Changes panel and adds its rail button for that preview. Accepted.
3. `git.draft_commit_message` (the Draft from diff button's command) and `ai.changes_revert` (Revert AI Turn) are hidden with AI off. `ai.changes_accept_all` and `ai.changes_reject_all` stay, because LSP previews use them. Confirmed.

## Implementation notes

- `lane_record::init` returns early with AI off; `chat.setup` is `workbench && ai` (its handler already stops at `open_chat`'s AI-off notice, so no `ChatOnboarding`).
- Reused: `ai_off_window::opened_ai_off`, `lane_record_tests::run`, `refactor_preview_view_tests::{setup, rename, previewing, header, two_files, click, disk}` (made `pub(crate)`), `ChatPanel::set_provider_factory`, `PreflightRunner`, `KeySource`.
- Scope addition: `ai_changes_panel.rs:70` declares `refactor_preview_view` as `pub(crate)` under `cfg(test)` so the new test reaches its helpers.
- Carried T397 F1/F3 in refactor_preview_view.rs were not fixed: only the test module's visibility changed there; F3's copy (Simulation::resolve vs workspace_edit.rs resolve_depends) stays for a follow-up.
