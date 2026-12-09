# Chat: Set Up AI Chat… (T841)

Card T841 (Mac T1834), Claude Code onboarding card 4 of 5. Builds on
`f54h7bxs7n-chat-chooser.md`. Code: `crates/fe-workbench/src/chat_setup_command.rs`,
`chat_onboarding.rs`, `crates/fe-chat-view/src/{view,setup}.rs`.

- **A chooser the user asked for.** The chooser used to show only in an empty
  chat that can't send. `ChatView::ask_setup` / `close_setup` / `setup_asked`
  add a host-forced state: the chooser shows over any chat (turns too), in the
  guided steps' place, with a Close button (`chat-view-setup-close`). While it
  shows nothing sends and the composer keeps its draft. Choosing a row, Set API
  Key or Close ends it in the view itself (`press_setup_row`, `request_key`);
  a new chat, History or the header toggle make a new view, which has none.
- **Choosing keeps the chat as it was.** The row's `Chosen` event still goes to
  `choose_agent`, which only switches an *empty* chat; over a chat with turns
  choosing just closes the chooser. So the guided setup for Claude Agent is
  reached from an empty chat (or a new one), as before.
- **Rows.** `ChatOnboarding::ask(view, restoring)` marks the view as an opening
  (the preflight reruns, so the rows are current), and `refresh` sets the rows
  on an asked view whether or not it's hosted or its agent works. When the view
  ends it (`view_changed`, from the view's `observe`), `refresh` takes them off
  again.
- **The restore race.** A panel made by `chat.setup` may replace its view with
  the folder's newest chat a moment later (`ChatPanel::restore`). `ask` records
  whether a restore may still come (`ChatPanel::may_restore`); `attach` then
  asks the first new view that has turns. A new empty chat doesn't inherit it.
- **History and file picker** stand in the chat's place; `chat.setup` closes
  them (`ChatPanel::reveal_chat`). `ask_agent` closes an asked chooser so the
  draft it fills isn't hidden or refused. `chat_panel.rs` is untouched; the
  panel reaches are in `agent_actions.rs`, a child module of it.
- **Scrolling.** In a narrow, short panel the rows wrap taller than the panel
  and `EmptyState` centres its content, clipping both ends: Close and the
  settings link sat under the composer. The chooser is now in a `ScrollArea`
  (as the guided steps are) with a `min_h_full` wrapper, so it is still centred
  where it fits. Found by the test that clicks Close.
- **Toasts.** `workbench-chat-inline-no-key` says inline edit needs an Anthropic
  API key, with a Set API Key… action (`chat.set_api_key`);
  `workbench-chat-ask-no-key` says to set up AI chat, with Set Up AI Chat…
  (`chat.setup`).

## Review round 2 (F1, F2)

- Choosing the other provider for an empty chat (`ChatPanel::choose_agent`)
  makes a new view; the draft and the ready attachments are carried to it
  in both directions, with what the user took off (`ChatView::context_choices`).
  A file still being read lands only in the view it was attached to
  (chat_context.rs), so the switch waits until no read is pending, then runs.
- A chooser asked for while a saved Claude Agent chat resumes is carried to
  the view `replace_transcript` makes: `ChatOnboarding.resume` holds the
  resuming agent's epoch and the next attached view of the panel, once that
  agent has finished resuming, asks for the chooser. A resuming chat is one
  History opened, so no disk restore is also carried for it.
- Known: `ChatPanel.restoring` stays set when the newest saved chat is a
  Claude Agent one (chat_panel.rs, off limits here), so `may_restore` can
  over-approximate and the restore carry may reach a later view with turns.
