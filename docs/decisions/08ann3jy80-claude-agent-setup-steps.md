# Setting up Claude Agent in the chat: guided steps, Open Terminal and Retry (T840)

Card T840 (Mac T1833), Claude Code onboarding card 3 of 5. Builds on
`50t8wt9we2-ai-agents.md` § 4 ("What fe-acp never does", "States the panel
shows"), the chooser (`f54h7bxs7n-chat-chooser.md`) and the preflight
(`g30bkbs8zh-claude-agent-preflight.md`). Code:
`crates/fe-chat-view/src/setup_steps.rs`, `crates/fe-workbench/src/chat_setup.rs`,
and the hooks in `crates/fe-workbench/src/chat_onboarding.rs`.

## The login rule, as approved

§ 4 of the agents record says "Tenmoku offers no login button and runs no
login command". The card's spec records the user's approval:

> The user approved (2026-11-13) opening Tenmoku's own terminal with
> `claude /login` typed in and not entered: Tenmoku still never runs it,
> never calls `authenticate`, and never reads credentials. Open question 1
> (distribution) is unchanged.

So the login step's only button is **Open Terminal**: a new session of
Tenmoku's terminal with the login command written to its pty and no line
break. Nothing runs until the user presses Return in that terminal. Tenmoku
never runs an install or login command, never calls `authenticate` and never
reads credentials. The lead amends § 4 of the record (outside this card).

## Commands and links (checked 2026-12-07)

- **Install Claude Code.** `https://code.claude.com/docs/en/setup` (the old
  `docs.claude.com/en/docs/claude-code/setup` redirects there) leads with
  "Native Install (Recommended)": `curl -fsSL https://claude.ai/install.sh |
  bash` for macOS, Linux and WSL. Homebrew (`brew install --cask
  claude-code`) is its second tab, and npm comes later under "Install with
  npm". The step offers that page (Open Link) and the native command (Copy).
  It has no Open Terminal: a piped script is the user's to paste and read.
  Windows' PowerShell installer isn't offered; the page link covers it.
- **The adapter.** `npm install -g @agentclientprotocol/claude-agent-acp`
  (§ 4), which also updates one that's too old: Copy and Open Terminal.
- **Logging in.** The record names `claude /login`. Claude Code's
  authentication page (`https://code.claude.com/docs/en/authentication`)
  now gives `/login` only as a command inside a session. For a shell it
  documents `claude auth login` ("run `claude auth login` in your shell
  and select your organization in the browser"; "sign in again in the
  browser with `/login` or `claude auth login`"). So the step types
  `claude auth login`. The panel's Not logged in state still says
  `claude /login`, and its Copy Command copies that; both live in
  `chat_panel.rs`, which this card can't edit. Follow-up: switch that
  state's text (`workbench-chat-agent-not-logged-in`) and `LOG_IN` in
  `chat_panel.rs` to `claude auth login` together.

## When the steps show

- **In a Claude Agent chat with no turns, while the last preflight found
  something to set up.** That means `claude` missing, or the adapter missing
  or too old (the same answers the chooser's row calls "needs setup"). The
  steps replace the chooser (`ChatView::set_setup_steps`). An API chat
  never shows them.
- **Reaching them.** The chooser's Claude Agent row that needs setup is now
  chosen like a ready one (**Use**, `SetupAction::Choose`; T839 had Check
  Again there). Choosing it sets the header's Agent choice, and the new
  Claude Agent chat shows the steps. T839's comment on the row anticipated
  this.
- **While Retry checks,** the steps stay, and Retry reads "Checking…" and does
  nothing. A check with no earlier answer, or whose last answer was ready,
  still shows the chooser's Checking row with the composer read-only (T839
  C6, unchanged).
- **Layout.** The steps scroll as one, top-aligned, in the transcript's
  place: heading, hint, Retry, then the cards. A Chat panel 240 px wide wraps
  three steps taller than it, and the chooser's centred `EmptyState` frame
  would put Retry out of reach, so Retry comes first.
- **Each step** is Done (the found path and version: `/path (1.2.3)`, or
  "version unknown"), To do (the reason, the command and its buttons), or,
  for logging in, unmarked. Login can't be known before a session (§ 4), so
  its detail says "If you haven't yet". All three steps are always listed.

## Retry, and the prompt kept

- Retry is `ChatOnboarding::recheck`, the chooser's Check Again path. It
  runs the preflight again only where Claude Agent is offered (trusted, in
  git). Once the answer is ready, the chooser and the steps both go.
- **The composer stays open under the steps.** This differs from the
  chooser, which locks it. What's typed is kept through the steps' buttons
  and Retry, and nothing sends while they show: Send is disabled and
  Enter does nothing. Once they go, the same text sends. A send the panel
  refuses keeps its prompt, as AG12 already did.

## Not logged in

The panel shows § 4's states as text in place of the send (`block_send`), and
`chat_panel.rs` can't change here. So the view takes one more host item,
`ChatView::set_block_step`: a step drawn under the state while one shows,
compactly (its command and buttons in one row, no card), so a short panel
keeps the state's own Copy Command and Retry in reach. The
chooser follows each view (`cx.observe`). While the state's text is
`workbench-chat-agent-not-logged-in`, it sets the login step there, with
its Open Terminal button, and removes it for any other state. The text match
is the only signal the panel gives. Both sides read the same catalogue, so
it holds in every locale. A locale switch while the state shows drops the
step until the state is shown again. Follow-up, once `chat_panel.rs` is
free: have it say which state it shows.

## Open Terminal

- `TerminalPanel::add_shell_in(home)` starts a session in the home
  directory (`std::env::home_dir()`), never the folder, at once, through the
  panel's own `add_session`, and returns its view; the terminal dock is then
  shown. It runs the default profile's program as known now, with the
  profile's own folder dropped (a WSL profile's would otherwise go to
  `--cd`), or with no such profile `terminal.shell` or the login shell. It
  doesn't wait on profile detection or a folder check, so a default profile
  detection hasn't found yet starts the shell instead, and nothing it awaits
  can start the session somewhere else (review F1). It returns `None`, with
  nothing started, in a remote window or when the home directory isn't
  there; then nothing opens and a warning is logged.
- The command goes only to the view `add_shell_in` returned (review F2),
  through `TerminalView::queue_input` (review F3), with any CR or LF
  removed, in the same call that starts the session. A terminal view starts
  its shell at its first layout, which a tab not shown waits for until the
  user goes to it. `queue_input` holds the bytes until then and writes them
  as the session starts, before anything typed, pasted or dropped in it; a
  local view takes no input before it starts, and a remote one writes what
  was typed while it opened after them. So the command is never mixed into
  the user's own input, and nothing polls. Another Open Terminal, or a
  terminal the user starts meanwhile, changes nothing; a session closed
  before it starts gets nothing.
- The shell gets the bytes as typed input. A shell still starting reads
  them once its line editor is up, as with any typeahead.

## Strings

- fe-chat-view's generic labels: Done, To do, Copy, Copied, Open Link,
  Open Terminal, Retry (`chat-view-setup-*`). Its "Checking…" is reused.
- The step texts are in fe-workbench's `chat.ftl`
  (`workbench-chat-setup-step*`), reusing T839's configured-path and too-old
  texts. Commands and the link are `verbatim!` consts in `chat_setup.rs`.

## T839's carried findings

- **F4.** A settings change now checks again only where Claude Agent is
  offered. Elsewhere the check waits until the folder offers it again while
  a chooser wants one (`refresh`), or for the next chooser's opening. Test:
  `agent_settings_change_checks_nothing_where_claude_agent_is_not_offered`.
- **F5** (the `view(panel)` test helper copied from
  `chat_agent_tests.rs:234`). The chooser's test helpers are now shared:
  `chat_setup_tests` uses them rather than copying them. The copy in
  `chat_agent_tests.rs` (a `chat_panel` child, outside this card) remains.
  Follow-up: move `view` (`chat_agent_tests.rs:234`,
  `chat_onboarding_tests.rs`) into shared chat test support.
