---
task_uid: "01m969fa1p7cz9tmx3dhnx4apv"
task: "T841"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-workbench chat_setup_command::tests passes: set_up_ai_chat_opens_the_chooser, set_up_ai_chat_shows_the_chooser_with_a_key_set, inline_edit_without_key_toasts_with_set_api_key, ask_agent_without_provider_toasts_with_set_up_ai_chat"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-keymap --test menu --test l10n --test chat_bindings passes, with the View pins updated for Set Up AI Chat… right after Chat"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-workbench agent_actions menu_bar passes unchanged; chat_panel.rs is not modified"
    required: true
    manual: false
---

# Chat: Set Up AI Chat… command and View menu item opening the chooser; inline edit and Ask agent toasts point at it instead of "Set an API key in the chat" (Claude Code onboarding 4) (Mac T1834)

# Chat: Set Up AI Chat… command and View menu item, and inline edit and Ask agent pointing at it instead of "Set an API key in the chat"

User-approved 2026-11-13 (Claude Code onboarding in the AI chat, card 4 of 5). Builds on the chooser
card (the provider-neutral chat empty state) and `docs/decisions/50t8wt9we2-ai-agents.md` (T1779)
§ 5. Read the chooser card's `chat_onboarding.rs` first.

## What to build

1. **`chat.setup`, "Chat: Set Up AI Chat…"**: opens the chat panel, focused, showing the chooser
   (both rows with their current state) even when a choice is already usable; picking a row or
   closing it returns to the chat as it was. Declare it in a new
   `crates/fe-workbench/src/chat_setup_command.rs` on its own command struct with
   `context = "workbench"`, handled by an `init` that `lib.rs` calls beside `chat_panel::init`
   (as `chat.open` and `chat.set_api_key` are handled there). **Do not edit `chat_panel.rs`.**
   Title key `command-chat-setup` in `crates/fe-workbench/l10n/en-US/commands.ftl`.
2. **Menu item**: "Set Up AI Chat…" in the View menu right after "Chat"
   (`crates/fe-keymap/menus/fastedit.toml`, `title_key = "keymap-menu-set-up-ai-chat"`, key in
   `crates/fe-keymap/l10n/en-US/keymap.ftl`). Two fe-keymap tests pin the View menu and must be
   updated for the new item: `tests/menu.rs` (`ids(&bar, "View")[..9]`) and `tests/l10n.rs` (the
   menu text snapshot, both OS blocks). `tests/chat_bindings.rs` (`chat.open` right after
   `terminal.toggle`) must pass unchanged.
3. **Inline edit** (`inline_edit.rs` ~156, `workbench-chat-inline-no-key`, "Set an API key in the
   chat"): inline edit only works with the API chat's key, so the toast says so, e.g. "Inline edit
   needs an Anthropic API key", with a toast action "Set API Key…" running `chat.set_api_key`
   (`Toast::action`).
4. **Ask agent** (`agent_actions.rs` ~111, `workbench-chat-ask-no-key`, "The draft is in the chat:
   set an API key to send it."): "The draft is in the chat: set up AI chat to send it.", with a toast
   action "Set Up AI Chat…" running `chat.setup`.

Keep the two keys' names (`tests/agent_actions.rs` reads the key through `tr!`), change their values.

## Not in this card

A step or row in the first-run setup wizard: it would move the `setup_wizard` screenshot goldens
(Mac only). If wanted, it is a separate Mac card.

## Strings

`keymap.ftl` (menu), `commands.ftl` (command title), `chat.ftl` (toasts and actions). The l10n lint
checks key naming (`keymap-menu-…`, `command-<id>` derived from the id, `workbench-chat-…`) and
unused keys; literals go through `crates/fe-workbench/l10n-allow.toml` (`all = true`).

## Tests

New `crates/fe-workbench/src/chat_setup_command_tests.rs`, declared from `chat_setup_command.rs`.
GPUI test platform, Linux temp folders. The existing fe-workbench `tests/agent_actions.rs` and
`tests/menu_bar.rs` must pass unchanged.

## Notes

- Record design calls in the card's decision file, `docs/decisions/<lane>-*.md`.
- Linux-OK: no screenshot golden moves.

## Implementation notes

- Reused: `ChatOnboarding` rows and preflight (extended with `ask`), `ChatView::set_setup`'s chooser (extended with `ask_setup`/Close), `kiln_ui::ScrollArea` as `setup_steps.rs` uses it, the chooser tests' helpers (`chat_onboarding::tests`), `inline_edit::tests` helpers (made `pub(crate)`), `Toast::action`.
- Copy to share: `run_store` in `chat_setup_command_tests.rs` repeats `chat_panel_tests.rs:62` (private there; that file is outside this task's scope). Other tests also carry copies (`chat_changeset_tests.rs:66`, `chat_apply_state_tests.rs:99`, `lanes_tests.rs:99`).
- Design calls: `docs/decisions/x3dhnx4apv-chat-set-up-ai-chat.md`.
