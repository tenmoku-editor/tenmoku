# fe-workbench's terminal panel (T349): `workbench-terminal-…`.

## The panel (terminal_panel.rs)

# The panel's name in the dock's strip and its rail button's tooltip, while
# the active session's shell has set no title.
workbench-terminal-title = Terminal
# A session's tab until its shell sets a title. $number counts the sessions
# started since none was left, from 1.
workbench-terminal-numbered = Terminal { $number }
# A task's tab while another tab with its label is open. $label is the task's
# label, $ordinal which of its tabs this is, from 2.
workbench-terminal-task-numbered = { $label } ({ $ordinal })
# A task's tab once it passed. $label is the tab's name.
workbench-terminal-task-passed = { $label } ✓

# Over a remote window's terminal while the connection to the host is down:
# it takes no typing until it is back.
workbench-terminal-reconnecting = Reconnecting…
# The dim line a remote terminal prints where output made while the connection
# was down couldn't be kept.
workbench-terminal-output-lost = Output was lost while disconnected

# The status line, for a few seconds after a program in a terminal replaced
# the clipboard (OSC 52). $count is how many characters it copied.
workbench-terminal-copied = Terminal copied { $count ->
    [one] { $count } character
   *[other] { $count } characters
}

# An agent's terminal tab. $lane is the lane's number, $command what the
# terminal runs.
workbench-terminal-lane = lane { $lane } · { $command }
# The command that opens a terminal lane: a worktree and a terminal in it
# for a command line agent.
command-agent-new_terminal = New Agent Terminal
# A terminal lane's name, as the Agents panel lists it.
workbench-terminal-lane-name = Agent terminal
# The toast when a terminal lane's git worktree couldn't be made; its detail
# says why.
workbench-terminal-lane-not-made = Couldn't make a worktree for the agent

## Command blocks: the label at the right of a command's prompt row

# A command that exited 0 and ran over a second. $duration is how long it
# ran, as below.
workbench-terminal-block-passed = ✓ { $duration }
# A command that exited with another code. $code is the code, $duration how
# long it ran, as below.
workbench-terminal-block-failed = exit { $code } · { $duration }
# The same, when the shell didn't mark when the command started.
workbench-terminal-block-failed-untimed = exit { $code }
# How long a command ran, under a minute: $seconds whole seconds and $tenths
# tenths of one.
workbench-terminal-duration-seconds = { $seconds }.{ $tenths } s
# Under an hour: $minutes whole minutes and $seconds whole seconds.
workbench-terminal-duration-minutes = { $minutes } min { $seconds } s
# An hour or more: $hours whole hours and $minutes whole minutes.
workbench-terminal-duration-hours = { $hours } h { $minutes } min

## The strip's buttons: their accessible names and tooltips

workbench-terminal-new = New Terminal
workbench-terminal-kill = Kill Terminal

## Profiles: the caret beside the strip's +, its menu, and
## terminal.new_with_profile's picker

# The caret's accessible name and tooltip.
workbench-terminal-profiles = New Terminal with Profile
# The profile of the login shell, the one a terminal runs with no profile,
# on macOS and Linux.
workbench-terminal-profile-default = Default
# cmd.exe's profile on Windows, as Windows names it.
workbench-terminal-profile-cmd = Command Prompt
# The menu's one row while no profile is known.
workbench-terminal-profiles-none = No profiles found
# The toast when no profile has the name asked for. $name is that name.
workbench-terminal-profile-unknown = No terminal profile named { $name }
# The toast when a remote window is asked for a terminal profile: its
# terminals run the host user's login shell.
workbench-terminal-profile-remote = Terminal profiles aren't available in remote windows
workbench-terminal-profile-placeholder = Terminal profile…
workbench-terminal-profile-status = Enter to start a terminal, Escape to cancel

## Running a task: the toasts

# $label is the task's label.
workbench-terminal-task-cant-run = Can't run { $label }
# The toast's detail when the task's directory is missing. $path is it.
workbench-terminal-task-not-a-directory = { $path } is not a directory
# The toast's detail when the task names no program.
workbench-terminal-task-no-command = no command
# $title is the task tab's name.
workbench-terminal-task-couldnt-start = Couldn't start { $title }
# $title is the task tab's name, $code the code it exited with.
workbench-terminal-task-failed = { $title } failed (exit { $code })
# $title is the task tab's name: a signal ended it.
workbench-terminal-task-killed = { $title } was killed
# The toast's choice that shows the task's tab.
workbench-terminal-task-show = Show

## Renaming a session (terminal.rename's picker)

# The row that clears the session's name.
workbench-terminal-rename-clear = Use the shell's title
# The row that names the session. $name is the name typed.
workbench-terminal-rename-to = Rename to { $name }
workbench-terminal-rename-status = Enter to rename, Escape to cancel

## The find row (terminal_find.rs)

workbench-terminal-find-placeholder = Find
# Beside the query while none of the visible rows match it.
workbench-terminal-find-no-results = No results

## Sending a failed command to the agent

# The control at the end of a failed command's prompt line.
workbench-terminal-send-block = Send to an agent
# The chat's prompt. $command is the command line, $code its exit code.
workbench-terminal-send-prompt = `{ $command }` exited with code { $code }. What went wrong?
# The attachment's name when the shell didn't mark the command line.
workbench-terminal-send-no-command = Terminal command
# The command's title in the palette.
command-terminal-send_block_to_agent = Terminal: Send Command to Agent
