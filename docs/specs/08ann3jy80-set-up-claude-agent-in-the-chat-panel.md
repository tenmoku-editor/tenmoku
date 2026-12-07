---
task_uid: "01m969f9dy782msq08ann3jy80"
task: "T840"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-chat-view setup_steps::tests passes: steps_render_done_and_to_do, actions_emit_events"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-workbench chat_setup::tests passes: missing_claude_shows_install_step_with_link_and_command, missing_adapter_offers_copy_and_open_terminal, retry_reruns_preflight_and_enables_send, prompt_stays_in_the_composer, not_logged_in_state_links_to_the_login_step"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fe-workbench chat_setup::tests::open_terminal_types_the_command_without_running_it passes: the session starts in the home directory and the bytes written hold the command and no CR or LF"
    required: true
    manual: false
  - id: "C4"
    text: "chat_panel.rs is unchanged; terminal_panel.rs only gains add_shell_in (a pub(crate) TerminalPanel::add_shell_in(dir, window, cx) -\u003e Option\u003cEntity\u003cTerminalView\u003e\u003e that starts the default profile's program, or terminal.shell / the login shell, synchronously in dir through the existing add_session, overriding the profile's own cwd; None in a remote window or when dir isn't a directory; no second spawn path); the user's 2026-11-13 approval of the typed-in login command is quoted in docs/decisions/\u003clane\u003e-*.md"
    required: true
    manual: false
  - id: "C5"
    text: "Open Terminal types into exactly the session it started (review F1, F2): chat_setup::tests::a_profile_with_its_own_cwd_still_starts_in_home (a default profile whose cwd is the workspace) and chat_setup::tests::overlapping_open_terminal_requests_each_type_into_their_own_session pass, each request owning its own task and writing only to the view add_shell_in returned"
    required: true
    manual: false
  - id: "C6"
    text: "Typed command comes first (review F3): fe-terminal-view's view.rs only gains pub fn TerminalView::queue_input(\u0026mut self, bytes: Vec\u003cu8\u003e), which writes at once if the session has started and otherwise holds the bytes and writes them when it starts, before any key, paste or drop; crates/fe-terminal-view/tests/queued_input.rs queued_bytes_come_before_a_key_sent_at_start passes; chat_setup calls queue_input on the view add_shell_in returned, with no polling for view.terminal()"
    required: true
    manual: false
---

# Set up Claude Agent in the chat panel: guided steps to install claude and the adapter (link, copy command, Open Terminal with it typed in), claude /login typed in a terminal and never run, Retry re-running the preflight, prompt kept (Claude Code onboarding 3) (Mac T1833)

# Set up Claude Agent in the chat panel: guided steps to install claude and the adapter, log in in a terminal, and Retry

User-approved 2026-11-13 (Claude Code onboarding in the AI chat, card 3 of 5). Builds on
`docs/decisions/50t8wt9we2-ai-agents.md` (T1779) § 4 "States the panel shows" and "What fe-acp
never does", the chooser card (the Claude Agent row) and the preflight card (fe-acp `preflight`).
Read them first.

## What AG12 already covers, and what this adds

AG12 (T1793) shows § 4's states in place of the composer's send once a Claude Agent send or session
fails: adapter not installed (copy command, Retry), Claude Code not installed, not logged in
(`claude /login`, copy command, Retry, the refused prompt kept), adapter too old, and the rest.
This card does **not** redo those. It adds a guided setup shown **before** the first send, from the
preflight, and the actions § 4 lacks:

| Step | Shown when | Actions |
|---|---|---|
| 1. Install Claude Code | preflight: `claude` missing | Open the install page (link); Copy the install command |
| 2. Install the ACP adapter | preflight: adapter missing or too old | Copy `npm install -g @agentclientprotocol/claude-agent-acp`; Open Terminal with it typed in |
| 3. Log in to Claude Code | always listed, marked "if you haven't" (login can't be known before a session, § 4); AG12's Not logged in state links here | Open Terminal with `claude /login` typed in |
| Retry | always | re-runs the preflight; a passing check moves the row to ready and enables Send |

- Each step shows done (with the found path and version) or to do, from the preflight report.
- Step 1's command and link: check Claude Code's current install docs when implementing (native
  installer, Homebrew cask or npm) and pick the one the docs lead with; record the choice and the URL
  in the decision file. Step 3: check that `claude /login` is still the command (the record names it);
  if Claude Code now has another, use it and say so.
- **Open Terminal**: a new session of Tenmoku's own terminal in the home directory (never the
  workspace), with the command written to the pty **without** a line break, so nothing runs until the
  user presses Return. Use the existing APIs (`Workbench::open_terminal_in`, the panel's active
  `TerminalView`, `Terminal::input`); **do not edit `terminal_panel.rs`** (held by T1595, T1596,
  T1774, T1808, T1813). Tenmoku never runs an install or login command itself.
- **The prompt is kept**: text typed in the composer while setup is shown stays there through the
  steps and Retry, and sends once Claude Agent is ready; a send refused by AG12's states keeps it too.
- **The record's login rule.** § 4 says "Tenmoku offers no login button and runs no login
  command". The user approved (2026-11-13) opening Tenmoku's own terminal with `claude /login`
  typed in and not entered: Tenmoku still never runs it, never calls `authenticate`, and never
  reads credentials. Open question 1 (distribution) is unchanged. Quote this approval in the card's
  decision file; the lead amends § 4 of the record itself (the record is outside this card's scope).

## Where

- `crates/fe-chat-view/src/setup_steps.rs` (new, declared from `lib.rs`): a host-supplied list of
  steps (title, detail, done or to do, actions: copy text, open URL, open terminal with text) with
  Retry; rendering and events. Provider-neutral: the host passes localized text and commands.
  `view.rs` shows it in place of the chooser when the host sets it.
- `crates/fe-workbench/src/chat_setup.rs` (new, declared from `lib.rs`): steps from the preflight
  report and AG12's state, the actions (clipboard, `cx.open_url`, terminal), Retry re-running the
  preflight through the chooser card's `chat_onboarding` module. Not in `chat_panel.rs`.

## Strings

Generic action labels (Copy, Copied, Open Terminal, Open Link, Retry) in
`crates/fe-chat-view/l10n/en-US/fe-chat-view.ftl`; the step texts in
`crates/fe-workbench/l10n/en-US/chat.ftl`; commands as `kiln_l10n::verbatim!` literals. The l10n lint
checks key names (`chat-view-…`, `workbench-chat-…`) and unused keys; fe-workbench literals go
through `l10n-allow.toml` (`all = true`).

## Tests

- `crates/fe-chat-view/src/setup_steps_tests.rs`, declared from `setup_steps.rs`.
- `crates/fe-workbench/src/chat_setup_tests.rs`, declared from `chat_setup.rs`, with a fake
  preflight (the chooser card's seam) and a fake terminal shell (`TerminalPanel::set_shell` to
  `/bin/sh` reading its input, as the terminal tests do) to read back what was typed. GPUI test
  platform, Linux temp folders (`.txt`/`.go`).

## Notes

- Record design calls in the card's decision file, `docs/decisions/<lane>-*.md`.
- No screenshot golden moves: Linux-OK. If an audit scene shows the chat empty state, stop and say so.

## Implementation notes

- Decision file: `docs/decisions/08ann3jy80-claude-agent-setup-steps.md`. It
  quotes the 2026-11-13 approval and records the commands and links chosen.
- **Scope widened** (respec, revision 2) to `chat_onboarding.rs` and its
  tests. Its preflight answer and check are private, and Retry runs through
  them. The chooser's Claude Agent row that needs setup is now chosen
  (opening the steps) rather than Check Again, and four T839 tests now
  expect the steps in a Claude Agent chat. T839's carried F4 is fixed:
  settings rechecks are gated on the folder offering Claude Agent, with a
  test.
- **Login command:** `claude auth login`, not `claude /login`. Claude Code's
  authentication docs now give that for a shell; `/login` is in-session.
  AG12's Not logged in text and Copy Command in `chat_panel.rs` still say
  `claude /login`. Follow-up: change both together.
- **Reused:** `kiln_ui::EmptyState`/`Button` (the chooser's frame),
  `reply::reply_style` for the command's code style,
  `TerminalPanel::add_session` (through the new `add_shell_in`, its only
  addition to `terminal_panel.rs`), `Profile::options_in`,
  `Workbench::show_terminal_dock`, `Terminal::input`, `ChatOnboarding`'s preflight runner and refresh, its
  test helpers (now `pub(crate)`: `fake_preflight`, `open_chat`, `click`,
  `view`, `try_send`, `refused`), and `terminal_tabs_tests::{terminal,
  sessions, dock_shown}`.
- **Copies to share later (outside scope):**
  - `setup_steps_tests.rs`'s `draw`/`click`/`shown` copy
    `crates/fe-chat-view/src/setup_tests.rs:61-77`. `setup.rs` keeps its
    `tests` module private, and `setup.rs` isn't in this scope.
  - T839 F5: `view(panel)` is in `chat_onboarding_tests.rs` (now shared
    with `chat_setup_tests`) and `chat_agent_tests.rs:234` (a
    `chat_panel` child, out of scope).
- **Review round 1, F1/F2 (high):** after the respec,
  `TerminalPanel::add_shell_in(dir, window, cx) -> Option<Entity<TerminalView>>`
  starts the default profile's program (its own folder dropped) or the
  shell in `dir` synchronously through `add_session`, so home wins over a
  profile's cwd; `None` in a remote window or for a missing folder
  (`terminal_panel_tests::add_shell_in_starts_in_the_folder_given_or_nothing`).
  `chat_setup::open_terminal` types only into the view it returns, so
  overlapping requests and a user's own new terminal don't interfere
  (`a_profile_with_its_own_cwd_still_starts_in_home`,
  `overlapping_open_terminal_requests_each_type_into_their_own_session`).
  `ChatOnboarding` no longer holds a typing task.
- **Review round 2, F3 (high):** after the second respec, fe-terminal-view
  gains `TerminalView::queue_input(bytes)`: written at once to a started
  session, else held (a `queued` buffer) and written in `started` before the
  remote `opening` hold, so before any key, paste or drop. chat_setup
  queues the command on the view `add_shell_in` returned, in the same call;
  the polling task and its constants are gone. Tests:
  `fe-terminal-view/tests/queued_input.rs` (a key sent right at a local
  start, keys typed while a remote session opens, a queue after the start).
  Its `style`/`until`/`Holder` helpers repeat those in the crate's other
  integration test files (e.g. `tests/remote_open.rs:31-73`), each of which
  keeps its own; a shared `tests/support` module would be a follow-up.
