# The chat's chooser: Claude Agent or an Anthropic API key (T839)

Card T839 (Mac T1832), Claude Code onboarding card 1 of 5. Builds on
`50t8wt9we2-ai-agents.md` § 1 "Naming", § 5 "The Agent choice" and § 9, and on
`g30bkbs8zh-claude-agent-preflight.md`. Code: `crates/fe-chat-view/src/setup.rs`,
`crates/fe-workbench/src/chat_onboarding.rs`.

- **When it shows.** In place of an empty transcript while the chat can't send:
  an API view with no provider (no key), or a hosted (Claude Agent) view whose
  agent isn't known to send: the preflight found something missing or too old,
  the folder stopped offering Claude Agent, or the check for its opening or for
  changed settings is under way, whatever an earlier one found. So an empty
  Claude Agent chat's composer stays closed through every recheck, after a
  failure (review F2) or a success (review F3, C6), until the answer for things
  as they are now; the agent row shows "Checking…" meanwhile. A chat with turns
  never shows it; an API chat whose key went after it had turns keeps the old
  no-key bar over its transcript (same `chat-no-key` selector).
- **Provider-neutral view.** `ChatView::set_setup(Option<ChatSetup>)`: heading,
  hint, rows (id, title, detail, state, action) and whether the settings link
  shows, all the host's text. The view's own strings are generic: "Checking…",
  the "Use" and "Check Again" buttons and "Open agent settings". With no setup
  set, a view with no provider shows the no-key heading and Set API Key button,
  so hosts that never set one (and `tests/view.rs`) see what they saw before.
- **A second event type.** The chooser emits `SetupEvent` (`Chosen(id)`,
  `Retry(id)`, `OpenSettings`), not new `ChatViewEvent` variants: `chat_panel.rs` matches
  `ChatViewEvent` exhaustively and can't be edited here. A row whose action is
  `SetKey` emits the existing `ChatViewEvent::SetKeyRequested`, which the panel
  already turns into `chat.set_api_key`; its button keeps `chat-set-key`.
- **Row states.** Ready (with what was found), needs setup (a reason), checking,
  unavailable (a reason). A checking or unavailable row has no button whatever
  its action says. The Claude Agent row that needs setup offers Check Again
  (`SetupAction::Retry`, emitting `SetupEvent::Retry(id)`; the view's generic
  `chat-view-setup-retry` text), which reruns the preflight: card 3's guided
  setup is what choosing it will open; until then the reason (the existing
  `workbench-chat-agent-*-missing` / too-old texts, or new ones for a configured
  path that can't run), the settings link and Check Again say what to do.
- **Setting the header choice.** The panel's Agent toggle is private to
  `chat_panel.rs`, and nothing public reached it. The respec added
  `agent_actions.rs` to the scope: a child module of `chat_panel`, so
  `ChatPanel::choose_agent(kind)` there calls the existing `toggle_agent`
  (empty chats only, Claude Agent only where offered; new chats then keep it).
  `chat_panel.rs` is unchanged.
- **Reaching the views.** `cx.observe_new::<ChatView>`, deferred until the
  maker's update is out, finds the window's `Workbench`; one `ChatOnboarding`
  entity per workbench (a global map, removed on release) follows each view's
  `SetupEvent`s and refreshes their rows on the workbench's `RootChanged` and
  `TrustChanged`, the Chat panel's notifications (its key) and the preflight's
  answer. Rows are compared before they're set, so the refreshes don't loop.
- **When the preflight runs.** On the background executor, afresh each time a
  chooser opens, that is a view comes to want one (a new empty chat of either
  kind, an API chat whose key went), while the folder offers Claude Agent
  (trusted, in a git repository: the panel's own test); when the folder comes to
  offer it while a view wants the chooser; on Check Again; and whenever
  `agents.claude_code` changes after it has run (other settings don't). Nothing
  is cached past the next opening, so a program installed or removed since shows
  in the next chooser (review F1). Never in an untrusted or non-git folder, where
  the row says why without it. A newer run drops an older one's answer. It is per
  window: a window that never wants the chooser never runs it.
- **Test seam.** `PreflightRunner` global: settings in, a `Task` of the answer
  out (the real one spawns fe-acp's check on the background executor), so a
  test's fake host can hold a check open. Under `cfg(test)` its default
  answers "both found" at once without running anything, so no fe-workbench
  test runs the machine's `claude` (as `ChatStateDir` defaults to none under
  test).
- **Settings link.** There is no way to open the Settings tab at a key or
  section: `open_settings_ui` opens it with its search focused, and the only
  way to set that search is a test-only accessor in `settings_editor.rs`, which
  is outside this card. So the link opens the Settings tab, unfiltered (the
  spec's fallback). Follow-up: a `SettingsEditor` method to open at a key
  prefix (setting its search, or selecting the first `agents.claude_code`
  row), which the link then calls with `agents.claude_code`.
- **Naming.** The rows are "Claude Agent" and "Claude (API key)" (the header's
  existing keys). "Claude Code" appears only where it names the installed
  program: the detail line, the ready row's versions and the missing-program
  reasons.
