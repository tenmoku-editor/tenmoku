# A window with the AI features off (T562, Mac T2601)

Card 2 of "AI off by default". Card 1 added the user-only `[experimental] ai`
setting; this card makes a window honour it.

## The no-AI path is "remote or AI off"

The remote window's no-AI path (T2058,
`hyrbk57b17-remote-no-ai-scope.md`) was keyed on remoteness. It is now keyed
on two facts a window fixes when it opens:

- **remote**: `Dock::new` takes it as its own argument. Before, the dock
  derived it from having no AI panels, so a local window without them would
  have counted as remote and lost its bookmarks.
- **ai**: the dock was built with the AI's panels, which
  `Workbench::with_location` makes only in a local window with
  `ai_features::enabled` (the launch value).

`SidebarPanel::offered(remote, ai)` leaves out `LOCAL_ONLY` (Agents, Chat,
AI Changes, Databases) in a remote window, as before, and `AI_ONLY` (Agents,
Chat) without `ai`. `Workbench::refuse_remote` shows the remote notice in a
remote window and `workbench-dock-ai-off` in an AI-off local one.

## The `ai` key-context flag

`AI_CONTEXT = "ai"` is on the root's key context only in a local window with
the AI features on. `chat.open`, `chat.ask_about_selection`, `chat.new`,
`chat.set_api_key`, `chat.clear_api_key` and `agent.show_panel` need it
instead of `!remote`. So a remote window's palette hides them as before, and
now hides the two API-key commands too (user decision 1, 12-18). Key
bindings keep their own contexts: the chat key still reaches the workbench
in a remote or AI-off window, which then shows its notice.

## Why AI Changes stays

AI Changes is not in `AI_ONLY`. An LSP refactor's preview
(`Origin::Lsp`, `refactor_preview_view.rs`) shows a multi-file rename's
edits there and adds its rail button, AI features or not (user decision 2).
It's still never offered in a remote window.

## The launch value

Kiln registers commands before it installs the settings, so fe-workbench
can't read `GlobalSettings` in `init`. `fastedit::config::shipped` reads
`experimental.ai_enabled()` from the launch `SettingsStore` and calls
`fe_workbench::set_ai_features` in its `.commands(…)` closure, before
`register_commands`. Unset, `ai_features::enabled` is true, so test apps
keep today's behaviour. A later change to the setting shows a toast saying
it applies after a restart; kiln has no restart action, so it has no
button.
