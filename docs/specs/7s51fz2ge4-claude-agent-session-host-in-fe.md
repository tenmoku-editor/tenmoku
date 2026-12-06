---
task_uid: "01m7aznp0cnkf13m7s51fz2ge4"
task: "T1792"
rev: 7
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Carried F7 (high): a `request_permission` whose tool is `SandboxNetworkAccess` is never decided by policy, never remembered by \"Allow for this chat\", and refused without a prompt for a loopback host. Tests: with `other = \"allow\"` and a remembered `other` answer, such a request still prompts; a `localhost` one is refused; neither leaves a remembered answer"
    required: true
    manual: false
  - id: "C2"
    text: "Carried F10: a Bash call asking `run_in_background` runs in the foreground and ends before the turn's revision is frozen (fake agent)"
    required: true
    manual: false
---

# Claude Agent session host in fe-workbench: one adapter per window and root, the lane per chat, profile re-load, settings watch, permission requests through Policy, audit and trust changes (AI agents AG11, T1779)

# Claude Agent session host in fe-workbench: one adapter per window and root, the lane per chat, profile re-load, settings watch, permission requests through Policy, audit and trust changes (AI agents AG11, T1779)

Source: `docs/decisions/50t8wt9we2-ai-agents.md` § 13, card **AG11** — T1779's decision record (AI agents: Claude Agent over ACP, a tool loop for the API chat, permissions and review), approved by the lead with round-4 findings F6–F11 carried into card criteria (§ 14). Read the record's sections the card cites before starting.

Linux-OK: the card can be built and tested on Linux (§ 13; no card in the plan is Mac-only).

## The card, verbatim from § 13

**AG11. Claude Agent session host.** Size **m**. Deps: AG1, AG2, AG6, AG8,
and agent-lanes cards 1, 3, 4, 5, 6, 7, 8 and 18. Linux-OK.
**[Cargo deps]** (workspace-internal only: fe-workbench gains `fe-acp`; no
new external crate, so `deny.toml` is unaffected)

- Files:
  - `crates/fe-workbench/Cargo.toml` (`fe-acp.workspace = true`; AG5 put
    `fe-acp` in the root's workspace dependencies);
  - `Cargo.lock`;
  - `crates/fe-workbench/src/acp_host.rs` (new):
    - one adapter per window and root;
    - resolving the programs with `fe_lsp::LoginPath`;
    - the lane per chat, with Update lane before a prompt and freezing at
      turn end;
    - the profile re-load on a settings change;
    - watching § 3's Claude Code settings files while a session is open,
      cancelling the turn on a widening change;
    - permission requests through `Policy` and the hard rules;
    - the audit;
    - trust changes (cancel, `Cancelled`, shutdown);
  - `crates/fe-workbench/src/lib.rs`.
- New test file: `crates/fe-workbench/src/acp_host_tests.rs`, against the
  fake agent binary.
- **Carried acceptance criteria** (§ 14):
  - **F7 (high):** a `request_permission` whose tool is
    `SandboxNetworkAccess` is never decided by policy, never remembered by
    "Allow for this chat", and refused without a prompt for a loopback host.
    Tests: with `other = "allow"` and a remembered `other` answer, such a
    request still prompts; a `localhost` one is refused; neither leaves a
    remembered answer.
  - **F10:** a Bash call asking `run_in_background` runs in the foreground
    and ends before the turn's revision is frozen (fake agent).

## Carried findings, verbatim from § 14

The fourth review of this record (round 4) found F6–F11. The approver
(Mac lead) took the record as proposed, with these carried to the cards
named below. Each is an acceptance criterion of that card in § 13. The
text of §§ 3, 6 and 12 above is not yet amended for them: where they
differ, the card's criterion wins.

- **F7 (high): `SandboxNetworkAccess` requests.**
  - **Gap.** Claude Code's live sandbox network requests reach
    `request_permission` with kind `Other`. § 7's fallback classes them
    `other`, so policy or a remembered class-wide answer could approve one,
    localhost included. `allow_once` then opens that host for the session.
  - **Fix.** A request whose tool is `SandboxNetworkAccess` is its own
    request, never class `other`:
    - always prompted, never decided by policy;
    - never remembered;
    - refused without a prompt for a loopback host (the § 3 loopback list).
  - **Card:** AG11 (`acp_host.rs`, permission requests), with the
    classification in AG1's `Policy`.

- **F10 (medium): background commands outlive cancel and freezing.**
  - **Gap.** Claude Code's Bash can run commands in the background,
    including after its own timeouts. They survive `session/cancel`
    (adapter `README.md:88-98`), and can keep writing the lane after its
    revision is frozen.
  - **Fix.** The adapter is always spawned with
    `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` (SDK `sdk.d.ts:3363`), on every
    spawn and respawn, so nothing is backgrounded. A detached process a
    command starts on its own is a stated limit. It is bounded by the
    sandbox to the worktree, and anything it writes after a freeze shows in
    the next revision.
  - **Card:** AG6 (`launch.rs`), with a test in AG11 that a background
    request runs in the foreground and ends before the turn's freeze.
  - **Where this is placed.** The approver's note put F10 on the API
    tool-loop card. But the gap is in Claude Code's Bash under the Claude
    Agent launcher: the API loop's `run_command` has no backgrounding. So it
    is placed on AG6 and AG11, and the approver can move it.

## § 12 The fake ACP agent, verbatim

### The fake ACP agent

`crates/fe-acp/src/bin/fe-acp-fake-agent.rs` is built with the crate's
`Agent.v1()` (`src/role/acp.rs:312`; `examples/simple_agent.rs` is the
pattern). It plays a JSON script given as its argument:

- updates to send;
- permission requests, and the option it expects back;
- `authRequired` on new or prompt;
- a stop reason;
- exiting mid-turn.

It records what it received.

- In-process tests run the same agent over `Channel::duplex()`
  (`src/jsonrpc.rs:7380`).
- Process tests (spawn, crash, shutdown, stderr) run the binary through
  `CARGO_BIN_EXE_fe-acp-fake-agent`.
- fe-acp's tests assert:
  - the `initialize` capabilities;
  - the security profile of § 3, as JSON, **byte-identical** on
    `session/new`, `session/load`, `session/resume` and the load after a
    crash;
  - a settings change that changes the profile sends `session/load` with the
    new one before the next prompt;
  - each class level mapping: a `deny` class's tools absent from `tools`, an
    `ask` class's tools in the ask rules;
  - the inherited-settings check, over a fake home and a fake main checkout
    and worktree. Each accepted key passes, and each widening case refuses
    with its file and key named. The widening cases are:
    - in `sandbox`: `excludedCommands`, `filesystem.allowWrite`,
      `filesystem.disabled`, `enabled: false`,
      `allowUnsandboxedCommands: true`, `network.allowUnixSockets` (a Docker
      socket), `network.allowAllUnixSockets`, `network.allowLocalBinding`, a
      loopback `allowedDomains` entry, and an unknown key;
    - `permissions.additionalDirectories`;
    - `permissions.allow` with bare `Edit`, `Edit(//etc/**)`, `Edit(~/x)`,
      `Write(../x)`, and a relative `Edit(src/**)` in the **user's** file.
      The same relative rule in a project file is accepted;
    - `permissions.allow` network grants: `WebFetch(domain:localhost)`,
      `WebFetch(domain:127.0.0.1)`, `WebFetch(domain:*)` and a bare
      `WebFetch` are refused, and `WebFetch(domain:docs.rs)` is accepted;
    - each case placed in each source of § 3's table: the main checkout's
      `settings.local.json`, and a file in a fake `managed-settings.d`
      directory, included;
    - a managed-preferences domain present in the fake macOS location
      refuses, naming the source as uninspectable;
    - a file that doesn't parse.

    Keys outside the three it reads, such as `env`, are never kept;
  - a settings file changed to a widening value mid-turn cancels the turn,
    answers pending requests `Cancelled`, and refuses the next prompt. So
    does a widening file added to `managed-settings.d`;
  - the git directories in `filesystem.denyWrite`, over temporary
    repositories:
    - for a main-checkout root, the common dir and the lane's admin dir;
    - for a root that is itself a linked worktree, those plus the root's
      own admin dir;
    - a `rev-parse` failure refuses the session;
  - with `mcp_servers = true`: `other = "ask"` puts `mcp__*` in the ask
    rules and `strictMcpConfig` is off; `other = "deny"` sets
    `strictMcpConfig: true` despite the opt-in;
  - `Cancelled` answers after cancel;
  - the state for each failure in § 4's table.

## § 12 Workbench tests, verbatim

### Workbench tests

Workbench tests use GPUI's test platform, and Linux temp folders (`.txt` and
`.go` files, not `.rs`, so no language server starts).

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

## Scope beyond the card's file list

- `crates/fe-workbench/l10n-allow.toml`: the `all = true` literal lint.

## Notes

- Tests go in `crates/fe-workbench/src/acp_host_tests.rs`, against the fake agent binary. `CARGO_BIN_EXE_fe-acp-fake-agent` is set only for fe-acp's own integration tests, so the test needs another way to reach the binary (or an in-process fake over `Channel::duplex()`); if that needs a change in fe-acp, respec.
- Agent-lanes cards 1, 3, 4, 5, 6, 7, 8 and 18 (`docs/designs/agent-lanes.md` § Card breakdown) must be filed first; this card depends on them.

## Lead note (2026-11-13): launch what the preflight found

T1831 (Claude Agent preflight in fe-acp) finds `claude` and the ACP adapter on the login PATH, ~/.claude/local, mise shims and Homebrew. Launch the paths its result names instead of resolving them again with `LoginPath` alone, so the chat chooser (T1832) and the launcher never disagree (for example a `claude` found only in ~/.claude/local).

## Implementation notes

- **Reused:**
  - fe-acp's preflight and launcher (`fe_acp::preflight::check`, `fe_acp::launch::launch`).
  - The chat tool loop's `agent_settings`, `set_policy` and `decider` (`chat_tool_loop.rs`, made `pub(crate)`).
  - The chat's deny list (`chat_panel::chat_context::refusal`).
  - kiln-core's `ConfigWatcher` and `ExtraFiles` for Claude Code's settings files.
  - The workbench's worktree lanes (`open_worktree_lane`, `bring_into_lane`, `lane_turn`, `end_worktree_turn`).
  - fe-acp's fake agent, compiled into `acp_host_tests.rs` with `#[path]` and run as the adapter from the test binary itself.
- **Shared test helper:** `tests::settings_file` (`crates/fe-workbench/src/tests/mod.rs`) was lifted from `chat_panel_tests.rs:308`. Four private copies remain for a follow-up to switch over:
  - `crates/fe-workbench/src/chat_tool_loop_tests.rs:196`
  - `crates/fe-workbench/src/chat_panel_tests.rs:308`
  - `crates/fe-workbench/src/chat_picker_tests.rs:66`
  - `crates/fe-workbench/src/tests/git_auto_fetch.rs:128`
- **Drop-in additions:** a file added to or removed from a managed drop-in folder is seen at `ConfigWatcher`'s reconcile, within about 3 s, because the watcher watches each file's parent folder without recursing. Edits to files it already watches are seen at once. Seeing additions at once would need `ConfigWatcher` to watch a folder's entries (kiln-core).
- **Closing a session (rev 7):** fe-acp's `ClaudeAgent::close_session` (new, `crates/fe-acp/src/claude.rs`) drops the session from the agent's table at once, then sends `session/close`. The closed session's settings files leave the watch, and shutdown doesn't close it again. Both of the host's close paths use it and then re-set the watch.
- **Login changes (rev 7):** fe-acp's `AcpClient::auth_updates` (new, `crates/fe-acp/src/client.rs`) streams each `_auth/status_update` kind, and the host's auth pump tells the chats "Not logged in" as an update arrives. It is a separate stream rather than an `Incoming` variant, because a new variant would break the exhaustive `Incoming` matches in fe-acp's `tests/client.rs`, `tests/client_turns.rs` and `tests/outgoing_disconnect.rs`, which are outside this task's scope. The fake agent's turn can now send an auth status (`Turn::auth_status`).
