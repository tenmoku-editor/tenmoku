# fe-workbench's window chrome (i18n design, T1538): the title bar, the
# window's own prompts, and the branch widget's pickers: `workbench-chrome-…`.

## The title bar (title_bar.rs)

# The buttons' accessible names and tooltips; a tooltip adds the key.
workbench-chrome-back = Go Back
workbench-chrome-forward = Go Forward
# The project widget's accessible name. $name is the root folder's name.
workbench-chrome-project = Project: { $name }
workbench-chrome-open-recent = Open Recent…
# The branch widget's accessible name. $name is the branch, or HEAD's short
# id when detached.
workbench-chrome-branch = Branch: { $name }
# The same with how far the branch is from its upstream: $counts is `↑2 ↓1`.
workbench-chrome-branch-synced = Branch: { $name } { $counts }
workbench-chrome-branches-menu = Branches…
# The chip after the branch while agents work; a click shows the Agents panel.
# $count is how many lanes are Working.
workbench-chrome-agents-working = { $count ->
    [one] { $count } agent working
   *[other] { $count } agents working
}
workbench-chrome-go-to-file = Go to File
workbench-chrome-settings = Settings

## Restricted Mode (status_bar.rs, project_panel.rs, trust.rs)

# The status bar's pill, and the accessible name of it and of the project
# tree root's shield, while the window's folder isn't trusted.
workbench-chrome-restricted-label = Restricted Mode
# Their tooltip and description: $folder is the folder's full path.
workbench-chrome-restricted-detail = { $folder } isn't trusted. Tenmoku won't run this folder's code: its language servers, tasks and debug configurations stay off. Activate to review the folder's trust.
# A remote folder's: $folder is its path on $host, the host as typed.
workbench-chrome-restricted-detail-remote = { $folder } on { $host } isn't trusted. Tenmoku won't run this folder's code: its language servers, tasks and debug configurations stay off. Activate to review the folder's trust.
# Said to a screen reader as Restricted Mode turns on or off while the window is open.
workbench-chrome-restricted-on = Restricted Mode on: Tenmoku won't run this folder's code
workbench-chrome-restricted-off = Restricted Mode off: this folder is trusted

## The remote pill (remote_pill.rs), in a remote window's title bar

# What the pill reads while connected with forwarded ports. $host is the
# host as typed, $count the ports.
workbench-remote-pill-ports = { $host } · { $count }
# The tooltip in each state. $host is the host as typed.
workbench-remote-tip-connecting = Connecting to { $host }…
workbench-remote-tip-installing = Installing tenmoku-server…
workbench-remote-tip-installing-percent = Installing tenmoku-server… { $percent }%
workbench-remote-tip-connected = Connected to { $host }
# The connected tooltip, $text, with the heartbeat's round trip.
workbench-remote-tip-rtt = { $text } · { $ms } ms
# The connected tooltip, $text, with the forwarded ports.
workbench-remote-tip-ports = { $text } · { $count ->
    [one] { $count } forwarded port
   *[other] { $count } forwarded ports
}
workbench-remote-tip-reconnecting = Lost connection to { $host }. Reconnecting (attempt { $attempt }, next in { $seconds } s).
workbench-remote-tip-disconnected = Disconnected from { $host }. Your edits are kept.
workbench-remote-tip-sign-in = { $host } is waiting for you to sign in.
# The pill's accessible name in each state.
workbench-remote-name-connecting = Remote: { $host }, connecting
workbench-remote-name-installing = Remote: { $host }, installing the server
workbench-remote-name-installing-percent = Remote: { $host }, installing the server, { $percent } percent
workbench-remote-name-connected = Remote: { $host }, connected
# The connected name, $text, with the round trip.
workbench-remote-name-rtt = { $text }, { $ms } milliseconds
workbench-remote-name-ports = { $text }, { $count ->
    [one] { $count } forwarded port
   *[other] { $count } forwarded ports
}
workbench-remote-name-reconnecting = Remote: { $host }, reconnecting
workbench-remote-name-disconnected = Remote: { $host }, disconnected
workbench-remote-name-sign-in = Remote: { $host }, waiting for sign-in
# The pill's click menu: its accessible name and items.
workbench-remote-menu = Remote Connection
workbench-remote-menu-cancel = Cancel
workbench-remote-menu-show-log = Show Log
workbench-remote-menu-disconnect = Disconnect
workbench-remote-menu-forwarded-ports = Forwarded Ports ({ $count })
workbench-remote-menu-close-window = Close Remote Window
workbench-remote-menu-reconnect-now = Reconnect Now
workbench-remote-menu-reconnect = Reconnect
workbench-remote-menu-sign-in = Sign In

## Remote windows (remote_window.rs)

# The notice when a connect fails; its detail says why. $host as typed.
workbench-remote-cant-connect = Couldn't connect to { $host }
# The notice when a remote window's link drops and is tried again; it stays
# in the notification inbox until the link is back. $host as typed.
workbench-remote-lost = Lost connection to { $host }. Reconnecting…
workbench-remote-lost-detail = Your edits are kept.
# The notice when a dropped link can't be resumed: the host's session ended
# (its grace ran out, or the host restarted). $host as typed.
workbench-remote-gone = Disconnected from { $host }. Terminals and language servers there were stopped. Your edits are kept: Reconnect from the remote pill to start again.
# Why a remote folder can't be opened on this platform.
workbench-remote-unsupported = Remote folders need macOS or Linux.
# Why a remote folder can't be opened: nothing opens windows (tests).
workbench-remote-no-opener = Nothing here opens a window on a remote folder.
# `tenmoku --wait` given a remote location, which it can't wait on until a
# remote file's tab is its own (T2260). $target as typed: ssh://neon/src/app.
workbench-remote-wait = --wait can't wait on a remote location yet: { $target }. Open it without --wait.
# Show Log's tab title. $host as typed.
workbench-remote-log-title = Connection Log: { $host }

## Detected ports in a remote window (remote_ports.rs)

# A program on the host started listening. $port is a number (5173), $host
# the host as typed.
workbench-remote-port-listening = Port { $port } is listening on { $host }
# Forwards the port, then opens http://localhost:<port> in the browser.
workbench-remote-port-open-in-browser = Open in Browser
workbench-remote-port-forward = Forward
# The notice when a port can't be forwarded; its detail says why.
workbench-remote-port-cant-forward = Couldn't forward port { $port }

## The Ports tab (ports_panel.rs), in a remote window's bottom panel

workbench-ports-title = Ports
workbench-ports-column-port = Port
workbench-ports-column-local = Local address
workbench-ports-column-process = Process
workbench-ports-column-source = Source
# Beside a forward's local address when the local port it asked for was
# taken, so it listens on the next free one. $port is the one asked for.
workbench-ports-in-use = { $port } was in use
# The Process column: the command name on the host, and its process id.
workbench-ports-process = { $process } ({ $pid })
workbench-ports-pid = pid { $pid }
# The Source column: where the row's port came from.
workbench-ports-source-detected = Detected
workbench-ports-source-task = Task "{ $name }"
workbench-ports-source-settings = Settings
workbench-ports-source-added = Added
# A row's buttons. Open in Browser forwards a detected port first.
workbench-ports-open = Open in Browser
workbench-ports-copy = Copy Address
workbench-ports-stop = Stop Forwarding
workbench-ports-forward = Forward
# The header's button, which opens a field for a port to forward.
workbench-ports-forward-a-port = Forward a Port…
# The field takes the host's port, or the host's port and a local one.
workbench-ports-field-placeholder = 3000 or 3000:13000
workbench-ports-field-name = Port to forward
workbench-ports-bad-port = Type a port, such as 3000, or the host's port and a local one, such as 3000:13000
# Forward a Port… or a row's Forward while the window has no connection.
workbench-ports-not-connected = Not connected to { $host }: reconnect, then forward the port
workbench-ports-empty = No ports yet.
workbench-ports-empty-hint = Ports your programs listen on appear here.
# A row's name to a screen reader: "Port 5173, localhost:5174", then each
# further part after a comma.
workbench-ports-row = Port { $port }, { $local }
workbench-ports-row-detected = Port { $port }, not forwarded
workbench-ports-row-part = { $text }, { $part }

## The terminal (workbench_chrome.rs)

workbench-chrome-terminal-name-placeholder = Terminal name…

## Switching and creating branches (git_branch.rs)

workbench-chrome-branch-create-row = + Create new branch…
workbench-chrome-branch-not-a-repository = Not in a git repository
workbench-chrome-branch-invalid-name = Not a valid branch name
workbench-chrome-branch-overwrite = Your local changes would be overwritten by checkout.
workbench-chrome-branch-stash-and-checkout = Stash & Checkout
workbench-chrome-branch-force-checkout = Force Checkout
workbench-chrome-branch-cancel = Cancel
# After the first ten paths the switch would overwrite: how many more.
workbench-chrome-branch-overwrite-more = { $count ->
    [one] and { $count } more
   *[other] and { $count } more
}
workbench-chrome-branch-cant-list = Can't list the branches
workbench-chrome-branch-pick-placeholder = Select a ref to checkout
workbench-chrome-branch-name-placeholder = Branch name
workbench-chrome-branch-not-found = Not found: { $name }
workbench-chrome-branch-cant-create = Can't create branch { $name }
workbench-chrome-branch-cant-switch = Can't switch to { $name }
# A branch row's mark on the branch checked out.
workbench-chrome-branch-current = current
workbench-chrome-branch-create = Create branch '{ $name }' and switch to it

# How long ago a branch's tip was committed.
workbench-chrome-branch-ago-now = just now
workbench-chrome-branch-ago-minutes = { $count ->
    [one] { $count } minute ago
   *[other] { $count } minutes ago
}
workbench-chrome-branch-ago-hours = { $count ->
    [one] { $count } hour ago
   *[other] { $count } hours ago
}
workbench-chrome-branch-ago-days = { $count ->
    [one] { $count } day ago
   *[other] { $count } days ago
}
workbench-chrome-branch-ago-weeks = { $count ->
    [one] { $count } week ago
   *[other] { $count } weeks ago
}
workbench-chrome-branch-ago-months = { $count ->
    [one] { $count } month ago
   *[other] { $count } months ago
}
workbench-chrome-branch-ago-years = { $count ->
    [one] { $count } year ago
   *[other] { $count } years ago
}
