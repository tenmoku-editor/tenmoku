---
task_uid: "01m7aznqryghf45w5thzm6v3xk"
task: "T1794"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "New test file `crates/fe-workbench/src/ai_changes_request_tests.rs` covers the text box, per-hunk Comment, Send, and one entry point that takes the instruction as the chat's next message or prompt"
    required: true
    manual: false
---

# Request changes and hunk comments in AI Changes: a text box and per-hunk Comment sent as the chat's next message or prompt (AI agents AG13, T1779)

# Request changes and hunk comments in AI Changes: a text box and per-hunk Comment sent as the chat's next message or prompt (AI agents AG13, T1779)

Source: `docs/decisions/50t8wt9we2-ai-agents.md` § 13, card **AG13** — T1779's decision record (AI agents: Claude Agent over ACP, a tool loop for the API chat, permissions and review), approved by the lead with round-4 findings F6–F11 carried into card criteria (§ 14). Read the record's sections the card cites before starting.

Linux-OK: the card can be built and tested on Linux (§ 13; no card in the plan is Mac-only).

## The card, verbatim from § 13

**AG13. Request changes and hunk comments.** Size **s**. Deps: AG10, AG12.
Linux-OK. **[chat_panel.rs]**

- Files:
  - `crates/fe-workbench/src/ai_changes_panel.rs` (the text box, per-hunk
    Comment, Send);
  - `crates/fe-workbench/src/chat_panel.rs` (one entry point that takes the
    instruction as the chat's next message or prompt);
  - `crates/fe-workbench/l10n/en-US/changes.ftl`.
- New test file: `crates/fe-workbench/src/ai_changes_request_tests.rs`.

## § 12 Workbench tests, verbatim

### Workbench tests

Workbench tests use GPUI's test platform, and Linux temp folders (`.txt` and
`.go` files, not `.rs`, so no language server starts).

## § 8 Review (How proposals reach review, Sending feedback back), verbatim

### How proposals reach review

- **API chat.** Each `propose_edit` in a turn adds to that turn's
  `Changeset` (`crates/fe-editor/src/changeset.rs:221`; `add_file` `:240`;
  `add_new_file` `:282`). Files with no editor go through
  `ai_changes_buffers.rs`.
  - When the turn ends with proposals, the workbench calls
    `Workbench::set_changeset` (`ai_changes_panel.rs:679`), and the AI Changes
    panel shows the turn as Review Changes does today.
  - Proposals on open files also show in their editors
    (`EditorView::set_proposals`).
  - Accept, Reject, Accept All, Reject All and Revert Turn work unchanged.
- **Claude Agent.** At each turn end, the lane's frozen revision is
  projected into a `Changeset` (agent-lanes card 18) and set the same way.
  The panel shows the newest turn, from either agent, with the agent's name
  in its header.

### Sending feedback back

The panel gains **Request changes**: a text box under the header, and a
per-hunk Comment that adds `path:rows` and the comment to that text.

- **Sending it** becomes the agent's next instruction:
  - **API chat:** the chat's next user message, with the rejected hunks and
    comments quoted.
  - **Claude Agent:** a `session/prompt` with the same text. Stale hunks are
    sent with the user's current text.
- Both go through `LaneStore::instruct` once agent-lanes card 6 lands. Until
  then they go straight to the chat panel.

### What waits for T1568's fuller panel

- review across several lanes at once;
- viewed-file marks;
- progress while an agent runs;
- comments delivered mid-run (steering);
- the side-by-side lane diff (agent-lanes card 15).

**Decision:**

- both agents' turns land in today's AI Changes panel through
  `set_changeset`;
- Request changes and hunk comments become the next prompt;
- the rest of T1568 is later work.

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

## Notes

- § 13 gives AG13 no separate Tests list; the criterion is the card's file descriptions. The test file is declared from `ai_changes_panel.rs`.

## Implementation notes

- Reused: `TextInput` (kiln-ui) for the box, `Button`, `AiChangesPanel::with_workbench`, `ChatView::set_composer_text` and `send_message` (so API chats and hosted Claude Agent chats both go through their own send path) in `ChatPanel::send_instruction`.
- The Request changes section is under the file rows and lists the selected file's hunks; Send is a button (Enter in the box is not wired, as the box has no window at construction).
- Rejected hunks are quoted as `-`/`+` diffs from the changeset's current hunks; stale hunks are not separately quoted.
- Test helpers (`draw`, scripted-provider chat setup, row click) are copied in `ai_changes_request_tests.rs`: the originals are private to `chat_store_tests.rs`, `chat_tool_loop_tests.rs` and `ai_changes_panel_tests.rs`, outside this task's scope. They should move to a shared test support module (follow-up).
- The Claude Agent prompt path is covered through the shared `send_message`; no ACP harness test here.
- `l10n-allow.toml` (outside the listed scope) gained two entries for the Send button id and the diff fence in the request message; the literals lint requires them.
- Review round 1: Send goes only to the chat showing when the turn's changeset was set (refused otherwise, text kept); the box is single-line, so Comment joins entries with two spaces and pasted newlines are not kept (a multiline composer is a follow-up); a draft with attachments in the chat's composer blocks Send rather than losing them; stale hunks are sent with the user's current text; new and deleted files list as one hunk; the hunk list is bounded (96 px, scrolls). The shared `draw`/chat setup helpers remain copied (see above).
- Review round 2: draw reused from fe_test_support; stale text kept across rejection; Send refused when the turn's owner is unknown. Not done, needing scope beyond the card: F4 (an instruction send path that leaves the composer's attachments and dismissed/removed context alone needs a `ChatView` method in fe-chat-view), F6 (a multiline request box needs the chat composer's `EditorView` or a multiline `TextInput`, in fe-chat-view/kiln-ui), F1 (carrying the originating conversation and agent on every reviewed turn, lane turns included, is in `lanes.rs`/`LaneStore`).
- Revision 3: `ChatView::send_instruction` (fe-chat-view) sends text with no context and leaves the composer, attachments and context choices alone; `ChatPanel::send_instruction` uses it. The request box is an `EditorView` built as the chat composer's is (multi-line, wrapped). `LaneStore::set_changeset` (lanes.rs) records the showing chat's conversation on lane 1's turn; another lane's turn is delivered only to the Claude Agent chat whose lane it is (`ChatPanel::owns_lane`); unknown owners are refused. The composer setup is one builder, `ChatView::composer_editor`, which `ChatView::make` and the request box both call. The lane-routing test covers the refusal (an API chat is not given another lane's turn); the Claude Agent chat that owns the lane being accepted is not tested, as the agent-chat harness is private to `chat_agent_tests.rs`, outside scope.
- Review round (rev 3, r1): F8 fixed: the request box is tied to its review (`AiChanges::generation`), cleared when another review replaces it, and a deferred Send checks the review is unchanged. F1 (lane 1 owner) is not fixed: the owner is still read from the showing chat in `LaneStore::set_changeset`. The handoff that must carry it is `agent_tools.rs:2311` (`set_changeset_returning`, the API chat's turn end) and `chat_changeset.rs:444` (`set_changeset`, Review Changes), outside the scope; they would pass the chat's ID taken when the turn started.
- F1 (rev 4): lane 1's owner is no longer read from the showing chat. `ChatProposals` carries its chat's id (`set_owner`, stamped by `ChatPanel::note_send` as each turn starts); `agent_tools::end_turn` passes it to `Workbench::set_changeset_returning` / `LaneStore::set_changeset_for` into `AiChanges.chat`, and Review Changes passes the asking chat's id (`Load.chat`, `Workbench::set_changeset_for`). A turn with no owner (`LaneStore::set_changeset`, as lane_worktree.rs calls it) is not sent to any chat. `LaneStore::chat_proposals` lost its `cfg(test)`.

### Round 2 notes

- F1: the owner is set by `ChatProposals::begin_turn` from the turn's own origin (the session is the chat's id), so the ToolLoop that owns the proposals stamps them as its turn begins. `ChatPanel::note_send` no longer looks lane 1's proposals up.
- F9: a hunk once stale is always quoted from the current buffer, rejected or not.
- F10 (carried): `click` and `select_row` in `ai_changes_request_tests.rs:116,126` copy the `Harness::click` and `click_row` methods in `ai_changes_panel_tests.rs:143,155`. Those are methods on that file's private harness, which is out of scope; they should move to shared test support in a follow-up.
