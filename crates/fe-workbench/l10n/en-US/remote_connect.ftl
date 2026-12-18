# fe-workbench's Open Remote sheet (remote_connect.rs, T2538):
# `workbench-remote-connect-…`. docs/designs/remote-development.md § 2 and
# design-system.md "The Open Remote sheet" word it.

## The sheet

# The sheet's heading on the Host step, and its name to a screen reader.
workbench-remote-connect-title = Open Remote
# The heading while connecting. $host is the host as typed.
workbench-remote-connect-title-connecting = Connecting to { $host }
# The heading on the Folder step, once connected.
workbench-remote-connect-title-folder = Open Folder on { $host }
# The buttons. Connect is the Host step's default; Back returns a step.
workbench-remote-connect-connect = Connect
workbench-remote-connect-cancel = Cancel
workbench-remote-connect-back = Back
workbench-remote-connect-show-log = Show Log
workbench-remote-connect-retry = Retry
workbench-remote-connect-open-settings = Open Settings
# The Folder step's default: opens the folder in the field.
workbench-remote-connect-open = Open

## The Host step

# The field's label, and its placeholder: the forms an ssh host takes.
workbench-remote-connect-host = Host
workbench-remote-connect-host-placeholder = ssh alias, user@host or user@host:port
# Under the field after Connect, while its value isn't an ssh host (a space,
# or a scheme other than ssh://), until it changes.
workbench-remote-connect-not-host = Not an ssh host
# The completion list's name to a screen reader.
workbench-remote-connect-hosts = Hosts
# Where a suggestion came from, at the right of its row: Open Recent, the
# user's ~/.ssh/config, or a host typed here before.
workbench-remote-connect-source-recent = recent
workbench-remote-connect-source-ssh-config = ssh config
workbench-remote-connect-source-typed = typed

## The Connecting step's status line. $host is the host as typed.

# ssh is starting.
workbench-remote-connect-connecting = Connecting to { $host }…
# An ssh sign-in prompt is up.
workbench-remote-connect-signing-in = Waiting for you to sign in to { $host }
# The bootstrap's probe: the host's OS, architecture and installed server.
workbench-remote-connect-checking = Checking { $host }…
# The server's release downloading into this machine's cache. $version is
# the release's, $asset the build's platform (linux-x86_64), $percent how
# much has come; the first is shown while the size isn't known.
workbench-remote-connect-downloading = Downloading tenmoku-server { $version } for { $asset }…
workbench-remote-connect-downloading-percent = Downloading tenmoku-server { $version } for { $asset }… { $percent }%
# The download's signature and checksum being checked.
workbench-remote-connect-verifying = Verifying…
# The server going up to the host. $percent is how much has gone.
workbench-remote-connect-installing = Installing on { $host }…
workbench-remote-connect-installing-percent = Installing on { $host }… { $percent }%
# The host's server refused the handshake once, so it's installed again.
# $theirs is its build, or why it refused.
workbench-remote-connect-reinstalling = tenmoku-server on { $host } is a different build ({ $theirs }). Reinstalling…
# The server is starting, until its handshake.
workbench-remote-connect-starting = Starting tenmoku-server…
# Connected: the sheet goes on to the Folder step.
workbench-remote-connect-connected = Connected to { $host }

## The Folder step

# The path field's name to a screen reader.
workbench-remote-connect-folder = Folder
# The list of the folder's entries, to a screen reader.
workbench-remote-connect-entries = Folder contents
# In the list's place when the host couldn't list the folder. $path is the
# folder, $error why.
workbench-remote-connect-list-failed = Couldn't list { $path }: { $error }

## The footnote, on a first connect to a host

workbench-remote-connect-footnote = Tenmoku installs its server in ~/.cache/tenmoku-server on { $host }. It runs only while you're connected.
# The link after the footnote, to the documentation.
workbench-remote-connect-learn-more = Learn more

## The error step: one message for each cause of a failed connect

# ssh's last stderr line follows, in code.
workbench-remote-error-ssh = Couldn't connect to { $host }:
workbench-remote-error-sign-in = { $host } didn't accept the sign-in.
workbench-remote-error-host-key = The host key for { $host } has changed. This could mean someone is intercepting the connection. Tenmoku won't connect until the key in ~/.ssh/known_hosts is fixed.
# $os and $arch are what uname says of the host.
workbench-remote-error-unsupported = tenmoku-server isn't built for { $os } { $arch }.
# $asset is the platform build (linux-x86_64).
workbench-remote-error-no-release = This development build has no matching tenmoku-server release. Set remote.dev_server to a server built for { $asset }.
workbench-remote-error-download = Couldn't download tenmoku-server { $version }: { $error }
workbench-remote-error-verify = The downloaded tenmoku-server failed its signature check and was deleted.
workbench-remote-error-cache = Couldn't keep tenmoku-server { $version } in { $dir }: { $error }
# Why the install failed follows, in code.
workbench-remote-error-install = Couldn't install on { $host }:
workbench-remote-error-dev-server-build = remote.dev_server is build { $theirs }, this client is { $ours }. Build it from the same checkout.
workbench-remote-error-dev-server = Couldn't read remote.dev_server { $path }: { $error }
# The handshake was refused again, after the server was installed again.
workbench-remote-error-still-refused = tenmoku-server on { $host } still refused the connection after reinstalling.
# A cause with no words of its own: the library's message.
workbench-remote-error-other = { $message }
