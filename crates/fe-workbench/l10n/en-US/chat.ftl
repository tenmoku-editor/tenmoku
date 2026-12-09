# fe-workbench's chat and AI strings (i18n design, W7): `workbench-chat-…`.

## The Chat panel (chat_panel.rs)

workbench-chat-history = History
workbench-chat-new = New Chat
workbench-chat-save = Save
workbench-chat-cancel = Cancel
workbench-chat-delete = Delete
workbench-chat-no-chats = No chats yet.
workbench-chat-untitled = Untitled chat
# A history row: $title is the chat's, $when how long ago.
workbench-chat-history-label = { $title }  ·  { $when }
workbench-chat-ago-now = just now
workbench-chat-ago-minutes = { $count }m ago
workbench-chat-ago-hours = { $count }h ago
workbench-chat-ago-days = { $count }d ago
# The saved chat, as a new one of its own, after another writer changed it.
workbench-chat-copy-title = { $title } (copy)
workbench-chat-changed-elsewhere = The chat was changed elsewhere; your turns were saved as a copy.
workbench-chat-cant-save = Couldn't save the chat: { $error }
workbench-chat-cant-open = Couldn't open the chat: { $error }
workbench-chat-cant-delete = Couldn't delete the chat: { $failure }
workbench-chat-untrusted = the folder isn't trusted any more
workbench-chat-delete-title = Delete this chat?
workbench-chat-delete-detail = “{ $title }” will be deleted for good.

## The model picker in the chat's header. A model's name, such as
## "Opus 5.5", is a product name and isn't translated.

# The picker button: $model is the chat's model, $effort its effort.
workbench-chat-model-effort = { $model } · { $effort }
# The picker button's name for a screen reader: $current is its label.
workbench-chat-picker-name = Model and effort: { $current }
workbench-chat-picker-model = Model
workbench-chat-picker-effort = Effort
# A picker row that is the chat's now: $name is its label.
workbench-chat-picker-current = { $name }, current
workbench-chat-effort-low = Low
workbench-chat-effort-medium = Medium
workbench-chat-effort-high = High
workbench-chat-effort-xhigh = Extra high
workbench-chat-effort-max = Max

## The API key form

workbench-chat-key-placeholder = Anthropic API key
workbench-chat-key-note = The key is kept in the system keychain and only sent to api.anthropic.com.
# $variable is the environment variable's name.
workbench-chat-key-env-wins = { $variable } is set, and is used instead of the stored key.
workbench-chat-key-from-env = Key from { $variable }
workbench-chat-cant-save-key = Couldn't save the API key: { $error }
workbench-chat-cant-clear-key = Couldn't clear the API key: { $error }

## Why a worker's save or delete didn't happen (chat_store_worker.rs)

workbench-chat-why-trust-changed = the folder's trust changed
workbench-chat-why-quitting = the app is quitting
workbench-chat-why-changed-elsewhere = the chat was changed elsewhere

## Applying a reply's code block (chat_apply.rs, chat_changeset.rs). A
## reason ends "Can't apply the block to { $file }: …".

workbench-chat-propose-edit-title = Propose a Chat Edit
workbench-chat-propose-edit-description = Proposes a chat reply's code block as a change in its file.
workbench-chat-review-title = Review a Chat Reply's Changes
workbench-chat-review-description = Loads every file edit a chat reply proposes into one AI changeset.
workbench-chat-cant-apply = Can't apply the block to { $file }: { $why }
workbench-chat-no-change = The block changes nothing in { $file }
workbench-chat-no-file = This block doesn't say which file it's for
workbench-chat-the-selection = the selection
# A SEARCH/REPLACE section: $number is its place, $first its first line.
workbench-chat-search-which = SEARCH { $number } ("{ $first }")
workbench-chat-search-empty = { $which } is empty
workbench-chat-search-absent = { $which } isn't in it
workbench-chat-search-repeated = { $which } is in it more than once
workbench-chat-sections-overlap = two of its sections change the same text
workbench-chat-why-outside = it's outside the folder
workbench-chat-why-folder-unreadable = the folder can't be read
workbench-chat-why-unresolvable = its path can't be resolved
workbench-chat-why-read-only = it's read-only
workbench-chat-why-binary = it's binary
workbench-chat-why-selection-unknown = the selection it was sent with was cut to fit, or isn't known
workbench-chat-why-selection-lost = the selection it was sent with is lost
workbench-chat-why-no-folder = no folder is open
workbench-chat-why-file-closed = its file is closed
workbench-chat-why-not-opened = it couldn't be opened in an editor
workbench-chat-why-another-block = the reply has another block for it
workbench-chat-why-no-parent = its folder isn't there
workbench-chat-why-nothing-to-search = it isn't there to search

## Files attached to a message (chat_context.rs)

workbench-chat-attach-placeholder = Attach a file…
workbench-chat-context-problems = Problems ({ $count })
workbench-chat-context-open-editors = Open editors ({ $count })
workbench-chat-cant-attach = Can't attach { $path }: { $reason }
workbench-chat-why-in-git = it's in .git
workbench-chat-why-secrets = it may hold secrets
workbench-chat-why-too-big = it's over 1 MiB
workbench-chat-why-no-folder-there = the folder isn't there
workbench-chat-why-folder = it's a folder
workbench-chat-why-changed = it changed while it was read
workbench-chat-why-link-missing = a link leads through a folder that doesn't exist
workbench-chat-why-links = too many links
workbench-chat-why-not-regular = it isn't a regular file
workbench-chat-why-file-for-folder = a file where a folder should be
workbench-chat-why-unsupported = can't check it on this system
workbench-chat-why-unreadable = it can't be read
workbench-chat-why-not-its-text = its text isn't from this file
workbench-chat-why-no-file = no such file

## The AI Changes panel (ai_changes_panel.rs)

workbench-chat-changes-none = No pending changes
workbench-chat-changes-apply = Apply
workbench-chat-changes-cancel = Cancel
workbench-chat-changes-accept = Accept
workbench-chat-changes-reject = Reject
workbench-chat-changes-accept-all = Accept All
workbench-chat-changes-reject-all = Reject All
workbench-chat-changes-revert-turn = Revert Turn
workbench-chat-changes-revert = Revert
workbench-chat-changes-revert-title = Revert the turn's changes?
# $files is the files' names, a line each.
workbench-chat-changes-revert-detail =
    These files were edited since the turn accepted its changes:
    { $files }

    Restoring them loses those edits.
# The header over a language server's previewed edit: $title is its title.
workbench-chat-changes-preview-header =
    { $title }: { $files ->
        [one] 1 file
       *[other] { $files } files
    }, { $edits ->
        [one] 1 edit
       *[other] { $edits } edits
    }
workbench-chat-changes-header =
    { $files ->
        [one] 1 file
       *[other] { $files } files
    }, { $hunks ->
        [one] 1 hunk
       *[other] { $hunks } hunks
    } pending
# A file row's counts, such as 2 pending.
workbench-chat-changes-count-pending = { $count } pending
workbench-chat-changes-count-accepted = { $count } accepted
workbench-chat-changes-count-rejected = { $count } rejected
workbench-chat-changes-count-stale = { $count } stale

## The inline edit input (inline_edit.rs)

workbench-chat-inline-placeholder = Edit selected code, or describe code to insert
workbench-chat-inline-no-key = Inline edit needs an Anthropic API key
workbench-chat-inline-set-key = Set API Key…
workbench-chat-inline-read-only = This editor is read-only
workbench-chat-inline-generating = Generating…  Cancel (Esc)
workbench-chat-inline-deleted-nothing = The selection was deleted: nothing edited
workbench-chat-inline-deleted-discard = The selection was deleted: the edit is discarded
workbench-chat-inline-changed = The selection changed: the edit is discarded
workbench-chat-inline-no-code = The reply had no code to apply
workbench-chat-inline-no-change = The reply changes nothing

## Asking the agent from elsewhere (agent_actions.rs)

workbench-chat-ask-no-key = The draft is in the chat: set up AI chat to send it.
workbench-chat-ask-set-up = Set Up AI Chat…
workbench-chat-ask-untrusted = The draft is in the chat: this folder isn't trusted, so it isn't sent.

## The tool loop (chat_tool_loop.rs)

# Under the transcript when a turn stopped at the round or time limit, its
# tools' results not yet sent.
workbench-chat-continue-note = Stopped at the turn's limit.
workbench-chat-continue = Continue

## Agent lanes (lanes.rs, lane_record.rs)

# A lane as shown, such as lane 2.
workbench-lane-label = lane { $number }
# Lane 1 of a window that doesn't hold its folder's lanes: its own chat,
# kept apart from the lanes another window holds.
workbench-lane-this-window = lane { $number } (this window)
# A new agent lane refused because another window holds the folder's
# lanes; $file names the file that window shows, as its title does.
workbench-lane-refused-window = Another window holds this folder's agent lanes: the one showing { $file }
workbench-lane-refused-other-window = Another window holds this folder's agent lanes
# Another Tenmoku process holds them.
workbench-lane-refused-process = Another Tenmoku window holds this folder's agent lanes
workbench-lane-refused-untrusted = This folder isn't trusted, so an agent can't have a worktree in it
workbench-lane-refused-session = That agent session already has a lane
workbench-lane-refused-exhausted = No lane numbers are left for this folder
workbench-lane-refused-pending = This folder's agent lanes are still being opened: try again in a moment
workbench-lane-refused-reopen = This folder's trust changed: open it again to have agent lanes here
# Reviewing a lane's changes, and bringing your files into its worktree.
command-agent-review_lane = Review Lane
command-agent-update_lane = Update Lane
# A lane command with no lane to act on.
workbench-lane-none = No agent lane to act on
# The toast once your files are in lane $lane's worktree.
workbench-lane-updated = Lane { $lane } has your saved files
# Update Lane refused. $revision is the lane's newest revision's number.
workbench-lane-update-undecided = Decide every change in revision { $revision } before updating the lane
workbench-lane-update-changed = The agent has written since the last review: review the lane first
workbench-lane-update-no-worktree = This lane has no worktree to update
workbench-lane-update-busy = The lane's worktree is busy: try again in a moment
# $files lists the files both you and the agent changed, $count of them.
workbench-lane-update-conflicts = { $count ->
    [one] Can't update the lane: you and the agent both changed { $files }
   *[other] Can't update the lane: you and the agent both changed these files: { $files }
}
# $error is what git or the system said.
workbench-lane-update-failed = Couldn't update the lane: { $error }
# Update Lane stopped after writing some files. $reason is why, a sentence.
workbench-lane-update-partly = Only some of your files reached the lane. { $reason }

## Claude Agent chats in the Chat panel (chat_panel.rs; the agents record,
## §§ 4, 5 and 9). "Claude Agent" and "Claude Code" are product names.

# The header's Agent choice.
workbench-chat-agent-api = Claude (API key)
workbench-chat-agent-claude = Claude Agent
# Its name for a screen reader: $current is its label.
workbench-chat-agent-name = Agent: { $current }
workbench-chat-picker-mode = Mode
workbench-chat-agent-picker-empty = Claude Agent's models and modes show once its session starts.
# Shown in place of the composer's send. Commands and settings keys are
# shown as they are.
workbench-chat-agent-adapter-missing = Claude Agent needs the ACP adapter. Install it with `npm install -g @agentclientprotocol/claude-agent-acp`, or set `agents.claude_code.adapter`.
workbench-chat-agent-claude-missing = Claude Agent runs your installed Claude Code, and `claude` wasn't found on your login shell's PATH. Install it, or set `agents.claude_code.claude`.
workbench-chat-agent-not-logged-in = Claude Code isn't logged in. Run `claude /login` in a terminal, then Retry.
workbench-chat-agent-too-old = Update the Claude Agent adapter to 0.106.0 or later.
workbench-chat-agent-sandbox-unavailable = Claude Code's sandbox isn't available on this system (on Linux it needs bubblewrap), so Claude Agent can't run commands safely here.
workbench-chat-agent-not-git = Claude Agent works in a git worktree, and this folder isn't a git repository.
workbench-chat-agent-disconnected = Claude Agent stopped.
workbench-chat-agent-failed = Claude Agent couldn't go on.
workbench-chat-agent-untrusted = Claude Agent stopped: this folder isn't trusted any more.
workbench-chat-agent-resuming = Resuming the Claude Agent session…
workbench-chat-agent-stopping = Stopping the Claude Agent turn…

## The chooser a chat shows while it can't send (chat_onboarding.rs, T839).
## "Claude Agent" is the label; "Claude Code" names the installed program.

workbench-chat-setup-heading = Choose how to chat
workbench-chat-setup-hint = Pick an agent for this chat. You can switch in the header while a chat is empty.
workbench-chat-setup-agent-detail = Uses your installed Claude Code and its own login
workbench-chat-setup-api-detail = Pay per use with your Anthropic API key
workbench-chat-setup-api-no-key = No API key yet
workbench-chat-setup-agent-untrusted = Claude Agent works only in a trusted folder.
# Ready, with what was found. $claude and $adapter are versions, or
# workbench-chat-setup-version-unknown.
workbench-chat-setup-agent-ready = Claude Code { $claude }, adapter { $adapter }
workbench-chat-setup-version-unknown = version unknown
workbench-chat-setup-claude-configured = The program set in `agents.claude_code.claude` can't be run.
workbench-chat-setup-adapter-configured = The adapter set in `agents.claude_code.adapter` can't be run.
# $version is the adapter's, $floor the oldest Claude Agent works with.
workbench-chat-setup-adapter-too-old = The Claude Agent adapter is { $version }: update it to { $floor } or later.

## The guided setup an empty Claude Agent chat shows while something is
## missing (chat_setup.rs, T840). Commands are shown as they are.

workbench-chat-setup-steps-heading = Set up Claude Agent
workbench-chat-setup-steps-hint = Claude Agent runs your installed Claude Code through the ACP adapter. Tenmoku never runs these commands: Open Terminal types one in for you to check and run. Then Retry.
workbench-chat-setup-step-claude = Install Claude Code
workbench-chat-setup-step-claude-detail = The Claude Code program, `claude`
workbench-chat-setup-step-claude-missing = `claude` wasn't found on your login shell's PATH. Install it from the install page, or set `agents.claude_code.claude`.
workbench-chat-setup-step-adapter = Install the ACP adapter
workbench-chat-setup-step-adapter-detail = The adapter Tenmoku talks to Claude Code through
workbench-chat-setup-step-adapter-missing = The adapter wasn't found on your login shell's PATH. Install it with npm, or set `agents.claude_code.adapter`.
workbench-chat-setup-step-login = Log in to Claude Code
workbench-chat-setup-step-login-detail = If you haven't yet: log in in a terminal, with your own Claude account. Tenmoku never sees it.
# A step done: where the program was found and its version ($version is
# dotted, or workbench-chat-setup-version-unknown).
workbench-chat-setup-step-found = { $path } ({ $version })
workbench-chat-agent-cant-resume = This Claude Agent session can't be resumed.
workbench-chat-agent-copy-command = Copy Command
workbench-chat-agent-retry = Retry
# The notice shown once, over the first Claude Agent chat.
workbench-chat-agent-notice-sent = What you send, and what Claude Code reads in this folder's worktree, goes to Anthropic under the account your Claude Code is logged into: a subscription, or an API key, as you set it up in Claude Code.
workbench-chat-agent-notice-settings = Claude Code's own settings, CLAUDE.md and hooks apply. Hooks run outside Tenmoku's control and can change files anywhere.
workbench-chat-agent-notice-mcp = MCP servers are off unless you turn them on (`agents.claude_code.mcp_servers`); then they run outside Tenmoku's control too.
workbench-chat-agent-notice-sandbox = Settings that loosen Claude Code's sandbox stop Claude Agent from starting.
workbench-chat-agent-notice-worktree = Claude Agent's work happens in a separate git worktree, and reaches your files only through review.
workbench-chat-agent-notice-commands = Commands run in Claude Code's sandbox, and each one is asked about as your agent settings say.
workbench-chat-agent-notice-dismiss = Got It
