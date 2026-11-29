# No AI in remote windows (T2058, remote 5d): scope gap

The decision is `docs/decisions/j8wvgszah0-remote-development.md` (D) § 10,
with design § 4 (rail). The card's scope is `dock.rs`, `lib.rs`,
`workbench_commands.rs`, `l10n/**` and the new test. None of C1 or C2 can
be met from those files alone. This note lists what's missing and the
smallest widening that covers it.

## Why the scope isn't enough

1. **Nothing makes a remote workbench (C1).** `Workbench::with_hosts`
   (`workbench.rs:495`) takes a `Launch` and a `HostSet` and always sets
   `location: launch_root.map(ProjectLocation::Local)` (`workbench.rs:879`).
   There's no way to give it a `ProjectLocation::Remote`, so the test can't
   "build a workbench with a Remote location and a fake HostSet" without
   a constructor in `workbench.rs`.
2. **The Dock is built in `workbench.rs` (C1).** `Dock::new` has one
   caller, `workbench.rs:621`, which makes the `ChatPanel` and
   `AgentsPanel` first (`workbench.rs:608`, `:617`). Building the Dock with
   `chat: None` and no `AgentsPanel` means changing that call. Stripping
   the panels after the fact isn't possible either: kiln-shell's
   `DockState` has `add_panel` and no `remove_panel`
   (`kiln/crates/kiln-shell/src/dock.rs:1121`).
3. **The commands are declared and handled outside scope (C2).**
   - `chat.open`, `chat.ask_about_selection` and `chat.new` are declared in
     `chat_panel.rs:560`, `:588` and `:605`. The first two are handled by
     `chat_panel::init` (`chat_panel.rs:2398`) through
     `Workbench::open_chat` / `ask_about_selection` (`chat_panel.rs:2245`,
     `:2259`).
   - `AgentsCommands` (`agent.show_panel`) is declared and attached in
     `agents_panel.rs:541`.
   - The palette hides a command only by its context expression
     (`kiln-shell/src/command_palette.rs:90`, `commands_in`). Hiding these
     in a remote window means either their `context = "workbench"` gains a
     key (for example `workbench && !remote`) in `chat_panel.rs` and
     `agents_panel.rs`, with the workbench root's key context
     (`workbench.rs:1321`) adding `remote`, or kiln-shell grows a filter.
   - The rail's show ops all go through `Workbench::run_dock_op`
     (`workbench_chrome.rs:807`). That is the one place a key binding for
     `agent.show_panel`, `chat.open` or an AI changes show
     (`DockOp::ShowAiChanges`, also run from `chat_tool_loop.rs:1076`,
     `lanes.rs:1035`, `refactor_preview_view.rs:241`) can show the notice
     and open nothing.
   - `agent_command` is a module (`agent_command.rs`, the chat's
     run-command tool), not a command id. With the chat panel absent no
     turn starts, so it can't run. D § 10 may mean the chat tool loop's
     use of it; that needs `chat_tool_loop.rs` if it must be gated itself.

## Proposed widening

- `crates/fe-workbench/src/workbench.rs`: a constructor taking the
  location (`Workbench::at(location, launch, hosts, …)`, with
  `with_hosts` calling it for a local location), which skips making
  `ChatPanel` and `AgentsPanel` for a remote one and passes
  `Option`s to `Dock::new`; the root's key context gains `remote` in a
  remote window.
- `crates/fe-workbench/src/workbench_chrome.rs`: `run_dock_op` refuses
  `ShowChat`, `ShowAgents` and `ShowAiChanges` in a remote window with the
  toast.
- `crates/fe-workbench/src/chat_panel.rs`: the `chat.*` commands' context
  gains `!remote`; `open_chat` / `ask_about_selection` refuse with the
  toast in a remote window (a key binding reaches them through
  `chat_panel::init` with no context check).
- `crates/fe-workbench/src/agents_panel.rs`: `AgentsCommands`' context
  gains `!remote`.
- `crates/fe-workbench/src/agents_panel_tests.rs` and any test reading
  `dock.agents()` as non-optional, if `Dock::agents` becomes an `Option`.

`dock.rs` then takes `agents: Option<Entity<AgentsPanel>>` and
`chat: Option<Entity<ChatPanel>>`, and `PANELS` gains the availability
predicate (`SidebarPanel::local_only`, true for Agents, Chat and AI
changes) that `Dock::set_ai_changes` and the rail consult.

## As built (rev 2)

The lead widened the scope as proposed; `chat_tool_loop.rs` is unchanged.

- **The window's remoteness** comes from its location when it opens:
  `Workbench::with_location(launch, location, hosts, …)` (`with_hosts` is
  it with the launch root as a local location). A remote location's
  workbench makes no `ChatPanel` and no `AgentsPanel` and builds its
  `Dock` with no `AiPanels` (`dock.rs`), so `chat` and `agents` are `None`.
  The dock keeps `remote` for the window's life, as the workbench keeps its
  hosts: `set_root` (out of scope) moves `location` to a local path, and a
  remote window re-rooting is a later card's, so `Workbench::is_remote`
  reads the dock, not the location.
- **The availability predicate** is `SidebarPanel::offered(remote)` over
  `LOCAL_ONLY` (Agents, Chat, AI Changes), beside `PANELS`.
  `SidebarPanel` itself gains no field: each panel's `SIDEBAR` is declared
  in its own module, most of them out of scope. The dock consults it where
  a panel could still reach a remote rail: `Dock::set_ai_changes` (the AI
  Changes panel is made on first use, from `ai_changes_panel.rs`),
  `Dock::run`'s show ops, and the rail foot (a saved layout placing one in
  the bottom panel).
- **Palette:** a remote window's root key context adds the `remote` flag
  (`REMOTE_CONTEXT`); `chat.open` (`workbench && !remote`),
  `chat.ask_about_selection` (`editor && !remote`), `chat.new`
  (`chat && !remote`) and `agent.show_panel` (`workbench && !remote`) are
  hidden there. `ai.show_changes` keeps its `workbench` context, which
  `typed_command_ids_tests.rs` (out of scope) pins, and C2 doesn't name
  it: in a remote window the palette lists it, and running it shows the
  notice.
  kiln's predicate matches a flag in any frame, so an editor's or the
  chat's frame under the workbench sees it.
- **The notice:** every route to those panels ends in a show op
  (`chat.open`, `chat.ask_about_selection` and the key commands through
  `Workbench::open_chat`, `agent.show_panel`, `ai.show_changes`, the AI's
  and the lanes' own code), so `Workbench::run_dock_op` refuses
  `ShowChat`, `ShowAgents` and `ShowAiChanges` in a remote window with the
  toast ("AI chat and agents aren't available in remote windows yet",
  `workbench-dock-remote-no-ai`) and does nothing else
  (`Workbench::refuse_remote_ai`). Key bindings keep their own contexts
  (`chat.open`'s is `workbench`), so a key still reaches the handler.
- **`chat.new`** is the chat panel's command, which a remote window has
  no panel to run: `chat_panel::init` handles it at the app too, where it
  reaches no panel, and shows the notice in a remote window (nothing in a
  local one, as before). Review round 1, F1.
- **`agent_command`** can't run: it's the chat tool loop's, and with no
  chat panel no turn starts.

## Known limits

- **Refactor previews** (`refactor_preview_view.rs`, LSP renames shown in
  the AI Changes panel, `Origin::Lsp`) would hit the same refusal in a
  remote window. No language server runs in a remote window until phase 6
  (D § 13), whose card should give the preview a home there.
- **`ai.show_changes`** is still listed in a remote window's palette
  (above); hiding it is a one-line follow-up with that test's pin.
- **`ai.inline_edit`** and the other `ai.changes_*` commands keep their
  contexts: D § 10 names chat and agents only. The `ai.changes_*` ones act
  on a changeset, which a remote window never has.
- **Reuse:** the test's `toasts`, `draw` and `rail` helpers are shared in
  `tests/mod.rs` (`tests::toasts`, `tests::draw`, `tests::rail`; review
  round 1, F2). Copies remain out of scope, for a follow-up to move onto
  them: `toasts` in `git_commands_tests.rs:94`, `git_conflicts_tests.rs:54`,
  `todo_commands_tests.rs:84` and `git_log_tests.rs:259`; `rail` in
  `tests/tool_window_placement.rs:103`; `draw` in 93 test files, among them
  `tests/rail_b3.rs:43`, `tests/activity_rail.rs:37` and
  `tests/host_set.rs:374` (`rg -n '^fn draw' crates/fe-workbench/src`).
  The test reuses `local_hosts` and `with_location` for its remote window
  rather than a fake host of its own.
