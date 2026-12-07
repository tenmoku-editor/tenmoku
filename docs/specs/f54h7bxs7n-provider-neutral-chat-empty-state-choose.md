---
task_uid: "01m969f4v8cchk5bf54h7bxs7n"
task: "T839"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-chat-view setup::tests passes: rows_render_with_host_state, choosing_a_row_emits_its_id, unavailable_row_cannot_be_chosen, settings_link_emits_open_settings"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-workbench chat_onboarding::tests passes: chooser_shows_preflight_state, choosing_claude_agent_sets_the_header_choice, api_key_row_without_key_asks_for_one, untrusted_or_non_git_folder_disables_claude_agent, agent_settings_change_reruns_preflight"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-chat-view --test view and cargo nextest run -p fe-workbench chat_key_tests pass unchanged (chat-no-key, chat-set-key, SetKeyRequested, read-only composer kept)"
    required: true
    manual: false
  - id: "C4"
    text: "chat_panel.rs is not modified; no UI label says \"Claude Code\" except where it names the installed program (decision record § 1 Naming)"
    required: true
    manual: false
  - id: "C5"
    text: "The chooser's frame is `kiln_ui::EmptyState`: `rg -n 'EmptyState' crates/fe-chat-view/src/setup.rs` finds it, and `rg -n 'text_center\\(\\)|size\\(px\\(24' crates/fe-chat-view/src/setup.rs crates/fe-chat-view/src/view.rs` finds nothing"
    required: true
    manual: false
  - id: "C6"
    text: "An empty hosted Claude Agent chat stays locked while the preflight for its current opening or changed settings is pending, even after an earlier success; a held-check test starts from success, changes the result to failure, tries to send before completion and is refused, and the chooser then shows the failure (review 01m970ts F3)"
    required: true
    manual: false
---

# Provider-neutral chat empty state: choose Claude Agent (your Claude Code login) or an Anthropic API key, with each row's real state and a settings link (Claude Code onboarding 1) (Mac T1832)

# A provider-neutral chat empty state: choose Claude Agent (your Claude Code login) or an Anthropic API key

User-approved 2026-11-13 (Claude Code onboarding in the AI chat, card 1 of 5). Builds on
`docs/decisions/50t8wt9we2-ai-agents.md` (T1779) § 5 "The Agent choice" (AG12, T1793: the header
choice, fixed per chat, Claude Agent only in trusted git folders), § 1 "Naming" and open question 2,
and on the preflight card (fe-acp `preflight`). Read them first.

## Today

`ChatView::set_provider(None)` (`crates/fe-chat-view/src/view.rs` ~441) shows `render_no_key`
(~1364): "Add your Anthropic API key" (`fe-chat-view.ftl` `chat-view-no-key`) and a Set API Key
button emitting `ChatViewEvent::SetKeyRequested`, which `chat_panel.rs` ~1856 turns into
`chat.set_api_key`. Nothing mentions Claude Agent.

## What to build

Replace the no-key state with a chooser of two rows and a settings link, shown when the chat's
current choice can't send (no API key for **Claude (API key)**, or a failed preflight for
**Claude Agent**) and the chat has no turns yet.

- **fe-chat-view stays provider-neutral.** New `crates/fe-chat-view/src/setup.rs` (declared from
  `lib.rs`): a host-supplied model of rows (id, title, detail line, state: ready / needs setup with a
  reason / checking / unavailable with a reason, and its action) set with a `ChatView` method, and
  the rendering. `view.rs` renders it in place of `render_no_key`. New events for "row chosen" and
  "open settings". The view never names an agent itself; the host passes localized text.
- **Rows (the host's text, in `fe-workbench` `chat.ftl`)**:
  - **Claude Agent**, detail "Uses your installed Claude Code and its own login". Its state comes
    from the preflight: ready with versions; claude or the adapter missing; adapter too old;
    checking. In an untrusted folder or one that isn't a git repository the row shows why and
    can't be chosen (§ 5, § 9). Choosing a ready row sets the header choice to Claude Agent for the
    new chat (AG12's API). Choosing a row that needs setup opens the guided setup when card 3 lands;
    until then it shows the reason and the settings link.
  - **Claude (API key)**, detail "Pay per use with your Anthropic API key". With no key its action is
    the existing Set API Key flow (`SetKeyRequested` → `chat.set_api_key`); with a key it is ready and
    choosing it sets the header choice to the API chat.
  - Labels follow § 1 "Naming": "Claude Agent" is the label; "Claude Code" appears only where the
    text names the user's installed program. Do not label anything "Claude Code".
- **Settings link**: opens the Settings editor at `agents.claude_code` (find the existing way to open
  settings at a key or section; if there is none, open Settings and say so in the decision file).
- **The workbench side**, new `crates/fe-workbench/src/chat_onboarding.rs` (declared from `lib.rs`):
  runs `fe_acp::preflight` on the background executor with `LoginPath::system()`'s PATH and the
  `[agents.claude_code]` settings, when a chat view first shows the chooser and when those settings
  change; feeds the rows to each chat view; handles the new events.
  **Do not edit `chat_panel.rs`** (held by T1794 and others): reach each `ChatView` with
  `cx.observe_new::<ChatView>` and its window's `Workbench`, and call the panel's and AG12's existing
  methods. If that is impossible, stop and respec.
- Keep what existing tests pin: the `chat-no-key` and `chat-set-key` debug selectors (on the
  chooser and the API key row's button), `SetKeyRequested`, and the composer read-only while no
  choice can send. `cargo nextest run -p fe-chat-view --test view` and the fe-workbench
  `chat_key_tests` must pass unchanged.

## Strings

New keys in `crates/fe-chat-view/l10n/en-US/fe-chat-view.ftl` (generic: the settings link, the
"checking" text) and `crates/fe-workbench/l10n/en-US/chat.ftl` (the rows). Keys follow the crate's
prefixes (`chat-view-…`, `workbench-chat-…`); the l10n lint checks key names and that every key is
used. New literals in fe-workbench go through `l10n-allow.toml`'s `all = true` lint.

## Tests

- `crates/fe-chat-view/src/setup_tests.rs`, declared from `setup.rs`
  (`#[cfg(test)] #[path = "setup_tests.rs"] mod tests;`).
- `crates/fe-workbench/src/chat_onboarding_tests.rs`, declared from `chat_onboarding.rs`, with a fake
  preflight result (a test seam in `chat_onboarding.rs`, not a real `claude`). Workbench tests use
  GPUI's test platform and Linux temp folders (`.txt`/`.go` files, so no language server starts).

## Notes

- Record design calls in the card's decision file, `docs/decisions/<lane>-*.md`.
- No screenshot golden shows the no-key state today (the chat scenes always have a provider), so no
  golden moves: Linux-OK. If one turns out to, stop and say so.

## Reuse (added 2026-11-26, reuse audit § 9)
- The chooser's frame (the centred icon, heading and hint, with the rows below) is `kiln_ui::EmptyState` from card T2153 (`.icon(..).heading(..).hint(..).action(rows)`), not a new hand-built block: four copies of that block already exist (`problems_panel.rs:1141`, `runs_panel.rs:768`, `search_panel.rs:2214`, `debug_panel.rs:888`), and this card would be the fifth. This card depends on T2153.
- `setup.rs` stays provider-neutral: it takes `EmptyState`'s strings from the host's rows, as above. The `chat-no-key` debug selector goes on the `EmptyState` through its `.selector(..)`.
- Name `EmptyState` in `## Implementation notes` as a reused component.

## Implementation notes

Design calls: `docs/decisions/f54h7bxs7n-chat-chooser.md`.

- **Reused.** `kiln_ui::EmptyState` is the chooser's frame (icon, heading, hint,
  rows and the settings link as its actions; `chat-no-key` via `.selector`).
  `kiln_ui::Button` for the row and link buttons. The header's existing labels
  (`workbench-chat-agent-claude`, `workbench-chat-agent-api`) and the existing
  Claude Agent reasons (`workbench-chat-agent-claude-missing`,
  `-adapter-missing`, `-not-git`). `acp_host::in_git_repository` and the
  panel's trust test for where Claude Agent is offered; `chat_panel::has_key`;
  `chat_tool_loop::agent_settings`; `agent_command::login_path`;
  `Workbench::open_settings_ui`; the panel's own `toggle_agent`, reached
  through `ChatPanel::choose_agent` in `agent_actions.rs`.
- **Respec.** `agent_actions.rs` (a child module of `chat_panel`, so it can call
  the private toggle) and this lane's decision file were added to the scope:
  nothing public set the header's Agent choice, and `chat_panel.rs` stays
  untouched.
- **New events as their own type.** `SetupEvent`, not `ChatViewEvent` variants:
  `chat_panel.rs` matches `ChatViewEvent` exhaustively.
- **Follow-ups to share.**
  - `chat_onboarding::preflight_env` (`crates/fe-workbench/src/chat_onboarding.rs`)
    builds the same `PreflightEnv` as `acp_host::launch_adapter`
    (`crates/fe-workbench/src/acp_host.rs:240-248`); `acp_host.rs` was out of
    scope, so `launch_adapter` should call `preflight_env` instead of its own
    copy.
  - Settings link: no way exists to open the Settings tab at a key (the search
    setter is test-only in `settings_editor.rs:730`), so the link opens the
    Settings tab unfiltered. A `SettingsEditor` "open at key prefix" method is
    owed; the link then passes `agents.claude_code`.
- **No goldens moved**: no screenshot scene shows a chat without a provider.
