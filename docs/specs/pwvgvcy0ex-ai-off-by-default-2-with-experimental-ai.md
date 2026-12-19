---
task_uid: "01ma5rn6pqvz3z8cpwvgvcy0ex"
task: "T562"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "An AI-off window builds no ChatPanel or AgentsPanel and its rail has no Agents, Chat or AI Changes button: tests::ai_off_window::an_ai_off_window_has_no_chat_or_agents_panel"
    required: true
    manual: false
  - id: "C2"
    text: "Dock::new takes remoteness as its own argument: an AI-off local window is not remote and keeps its bookmarks: tests::ai_off_window::an_ai_off_window_is_not_remote_and_keeps_bookmarks"
    required: true
    manual: false
  - id: "C3"
    text: "The root key context has the ai flag only in a local AI-on window; chat.open, chat.ask_about_selection, chat.new, chat.set_api_key, chat.clear_api_key and agent.show_panel need it: tests::ai_off_window::an_ai_off_palette_lists_no_chat_or_agent_commands"
    required: true
    manual: false
  - id: "C4"
    text: "Show ops for Chat and Agents with AI off show the AI-off notice and do nothing else; no agents status item: tests::ai_off_window::chat_and_agent_show_ops_say_ai_is_off, tests::ai_off_window::an_ai_off_window_has_no_agents_status_item"
    required: true
    manual: false
  - id: "C5"
    text: "AI on, a local window is as today, and remote windows are unchanged: tests::ai_off_window::an_ai_on_local_window_is_as_today and every tests::remote_no_ai test passes unchanged"
    required: true
    manual: false
  - id: "C6"
    text: "fastedit sets the launch value from the startup settings in config::shipped; changing experimental.ai shows a restart notice and changes nothing until then: tests::ai_restart_notice::changing_experimental_ai_says_it_applies_after_a_restart, tests::ai_restart_notice::changing_it_back_shows_nothing"
    required: true
    manual: false
---

# AI off by default 2: with experimental.ai off a window has no Chat or Agents panel, rail buttons, palette commands or agents status item (the remote no-AI path generalised to an ai key-context flag); changing the setting says it applies after a restart (Mac T2601)

# AI off by default 2: with `experimental.ai` off, a window has no Chat or Agents panel, its rail none of them, its palette no chat or agent commands; changing the setting says it applies after a restart

## Problem

`[experimental] ai` (card 1) is read by nothing. The only path that leaves
the AI out of a window is the remote one (T2058, ecbb281a6;
docs/decisions/hyrbk57b17-remote-no-ai-scope.md), and it is keyed on
remoteness:

- `Workbench::with_location` (crates/fe-workbench/src/workbench.rs:541)
  builds the `ChatPanel` and `AgentsPanel` only `(!remote)`
  (workbench.rs:668-675) and hands `Dock::new` (:679) an `Option<AiPanels>`.
- `Dock::new` then *derives* remoteness from it: `let remote =
  ai.is_none()` (crates/fe-workbench/src/dock.rs:1042), and bookmarks from
  `ai.is_some()` (dock.rs:1034). A local window built without AI panels
  would be treated as remote and lose its bookmarks.
- `LOCAL_ONLY` (dock.rs:264) and `SidebarPanel::offered(remote)` /
  `DockPanel::offered(remote)` (dock.rs:288, :296) decide the rail;
  `Workbench::run_dock_op` → `refuse_remote` (crates/fe-workbench/src/workbench_chrome.rs:904,
  :939) shows the toast.
- The root key context adds `REMOTE_CONTEXT` (crates/fe-workbench/src/lib.rs:465)
  in a remote window (workbench.rs:1442-1458), and the panel commands rule
  it out: `chat.open` `workbench && !remote`, `chat.ask_about_selection`
  `editor && !remote`, `chat.new` `chat && !remote`
  (crates/fe-workbench/src/chat_panel.rs:538, :566, :583), `agent.show_panel`
  `workbench && !remote` (crates/fe-workbench/src/agents_panel.rs:545).
- The agents status item follows the lanes Working
  (`sync_agents_status`, workbench_chrome.rs:79).

Nothing sets the AI state at launch either: kiln registers commands before
it installs settings, so fe-workbench can't read `GlobalSettings` in
`init`.

## Change

- **The launch value.** A new `crates/fe-workbench/src/ai_features.rs`:
  a global holding whether AI features are on for this run, set once
  (`pub fn set_ai_features(cx, enabled)`), and `pub(crate) fn enabled(cx)`,
  true when unset so test apps and every existing test keep today's
  behaviour. `fastedit::config::shipped` (crates/fastedit/src/config.rs:39)
  already has the launch `SettingsStore`: it reads
  `settings.settings().experimental.ai_enabled()` and sets the global in its
  `.commands(…)` closure before `register_commands` (config.rs:21; `Config::commands`
  takes an `FnOnce`), so main.rs is untouched.
- **Restart notice.** `ai_features` also observes
  `kiln::GlobalSettings<fe_config::Settings>` once, from `crate::init`
  (lib.rs:477), as `install_clipboard_log` does
  (crates/fe-workbench/src/workbench_root.rs:430): when
  `experimental.ai_enabled()` differs from the previous settings' and from
  the launch value, it shows an info toast (`toast::show`), "AI features
  turn on when you restart Tenmoku" / "…turn off…"; back to the launch value,
  nothing. There is no app restart action in kiln, so the toast has no
  button. New keys in crates/fe-workbench/l10n/en-US/workbench.ftl.
- **The flag.** `AI_CONTEXT = "ai"` beside `REMOTE_CONTEXT` (lib.rs:465).
  The root adds it in a local window with AI on (workbench.rs:1442-1458:
  the `if … || remote` guard gains the flag), so it is absent in a remote
  window and in an AI-off one. `chat.open`, `chat.ask_about_selection`,
  `chat.new`, `chat.set_api_key`, `chat.clear_api_key` (chat_panel.rs:538-583)
  and `agent.show_panel` (agents_panel.rs:545) use `ai` where they had
  `!remote` (`workbench && ai`, `editor && ai`, `chat && ai`): a remote
  window's palette hides them as before.
- **Panels and rail.** `with_location` builds `AiPanels` only when
  `!remote && ai_features::enabled(cx)` (workbench.rs:668). `Dock::new`
  takes `remote: bool` as its own argument (dock.rs:1014), so remoteness
  and bookmarks (dock.rs:1034, :1042) no longer follow the AI panels.
  Beside `LOCAL_ONLY`, an `AI_ONLY` list (Agents, Chat) and
  `SidebarPanel::offered(remote, ai)` / `DockPanel::offered(remote, ai)`.
  AI Changes stays offered with AI off: an LSP refactor preview
  (`Origin::Lsp`, refactor_preview_view.rs:230, :241) still makes and shows
  it. A remote window is unchanged: `LOCAL_ONLY` still applies there.
- **Refusal.** `refuse_remote` (workbench_chrome.rs:939) generalises: in a
  remote window as today (`remote_notice`, dock.rs:275); with AI off,
  `ShowChat` and `ShowAgents` show "AI features are off: turn on
  experimental.ai in Settings, then restart Tenmoku"
  (`workbench-dock-ai-off`, crates/fe-workbench/l10n/en-US/dock.ftl) and do
  nothing else. That covers a user's own key binding for `chat.open` or
  `agent.show_panel`, `Workbench::open_chat`, and the app-level
  `chat.new` / `chat.ask_about_selection` fallbacks in `chat_panel::init`
  (chat_panel.rs:3785, :3802), which show the AI-off notice where they show
  the remote one.
- **Status item.** `sync_agents_status` (workbench_chrome.rs:79) sets 0
  with AI off.
- **Decision note.** A short docs/decisions file recording that the remote
  no-AI path is now "remote or AI off", the `ai` flag, and why AI Changes
  stays (exempt from scope).

Keys, menus, the other AI commands and buttons, and background work are
cards 3-5.

## Tests

Reuse `tests::remote_no_ai::opened` (crates/fe-workbench/src/tests/remote_no_ai.rs:32)
and `palette_ids` (:68), and `tests::{rail, toasts, draw}`: set the AI
global off before calling `opened(cx, false)`. Don't copy them.

New crates/fe-workbench/src/tests/ai_off_window.rs (declared in
src/tests/mod.rs); export a `pub(super) fn opened_ai_off` there for cards
4 and 5:

- `an_ai_off_window_has_no_chat_or_agents_panel`: `dock.chat()` and
  `dock.agents()` are `None`; the rail has no Agents, Chat or AI Changes
  button.
- `an_ai_off_window_is_not_remote_and_keeps_bookmarks`: `is_remote` is
  false and the dock has its bookmarks.
- `an_ai_off_palette_lists_no_chat_or_agent_commands`: none of `chat.open`,
  `chat.ask_about_selection`, `chat.set_api_key`, `chat.clear_api_key`,
  `agent.show_panel`; `dock.show_project` still listed.
- `chat_and_agent_show_ops_say_ai_is_off`: `chat.open` and
  `agent.show_panel` run as a key would show the AI-off notice and record no
  dock op.
- `an_ai_off_window_has_no_agents_status_item`: with a lane Working, no
  `agents` item.
- `an_ai_on_local_window_is_as_today`: panels, rail buttons, palette ids
  and the `ai` flag on the root context.

New crates/fe-workbench/src/tests/ai_restart_notice.rs:

- `changing_experimental_ai_says_it_applies_after_a_restart`: launch value
  on, settings reloaded with `ai = false`: one toast; the window still has
  its Chat panel.
- `changing_it_back_shows_nothing`.

Unchanged and passing: every `tests::remote_no_ai::*` test.


## USER decisions (12-18)

1. The `ai` key-context flag means "a local window with AI on", so AI commands disappear from remote windows' palettes too, where today they are listed and then refuse. Accepted.
2. With AI off, a multi-file LSP rename still previews in the AI Changes panel and adds its rail button for that preview. Accepted.
3. `git.draft_commit_message` (the Draft from diff button's command) and `ai.changes_revert` (Revert AI Turn) are hidden with AI off. `ai.changes_accept_all` and `ai.changes_reject_all` stay, because LSP previews use them. Confirmed.

## Implementation notes

- New `ai_features.rs`: `set_ai_features` (re-exported from lib.rs),
  `enabled` (true when unset) and `init`, which observes
  `GlobalSettings<fe_config::Settings>` and toasts through the existing
  `toast::show` with `Toast::info`. The first settings it sees are taken as
  the launch settings; only a change away from the launch value toasts.
- `Dock` keeps an `ai` field beside `remote` (built with the AI panels) and
  `Dock::has_ai`; `offered(remote, ai)` on `SidebarPanel` and `DockPanel`,
  with `AI_ONLY` beside `LOCAL_ONLY`. Bookmarks follow `!remote`.
- `refuse_remote` keeps its signature (databases_panel.rs, outside scope,
  calls it): the given notice in a remote window, `workbench-dock-ai-off`
  otherwise. It covers `chat.open`/`agent.show_panel` (through
  `run_dock_op`), `ask_about_selection` (through `open_chat`) and the
  `chat.new` fallback.
- The agents status item reads `ai_features::enabled`, so a remote window is
  unchanged.
- USER decision 3 (`git.draft_commit_message`, `ai.changes_revert`) is about
  "the other AI commands", which the spec leaves to cards 3-5; nothing here
  changes them.
- Reused: `tests::remote_no_ai::{opened, palette_ids}`,
  `tests::{rail, toasts, draw, run_command, settings_file}`. Copies outside
  scope: the lane-turn and status-item lookup in
  `an_ai_off_window_has_no_agents_status_item` repeat
  `tests/title_bar.rs:220` (`turn`) and `:239` (`status_item`), private to
  that file; the `ops` one-liner repeats `tests/remote_no_ai.rs:85`; the
  settings `rewrite` in `ai_restart_notice.rs` repeats
  `acp_host_tests.rs:1229`. A follow-up could move them to `tests/mod.rs`.
