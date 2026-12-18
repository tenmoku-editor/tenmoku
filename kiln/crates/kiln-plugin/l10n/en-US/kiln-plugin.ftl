# kiln-plugin's messages: what a plugin's capabilities let it do, for the
# prompt that grants them, and why a plugin, its commands or its calls
# failed. `$plugin` is a plugin's ID, `$id` and `$command` command IDs;
# `$reason` is an error's own text.

## What a capability lets a plugin do (`warnings::describe`), in the prompt
## that grants it.

kiln-plugin-capability-buffer-read = read the text of your open files
kiln-plugin-capability-buffer-write = edit your open files
kiln-plugin-capability-commands = add commands, and run other commands
kiln-plugin-capability-decorations = mark up text and the gutter in your files
kiln-plugin-capability-status = show items in the status bar
# `$scope` is the folders' scope: `workspace`, the folders open in the
# workspace.
kiln-plugin-capability-fs-read = read any file in your { $scope ->
       *[workspace] workspace
    } folders
kiln-plugin-capability-fs-write = write any file in your { $scope ->
       *[workspace] workspace
    } folders
kiln-plugin-capability-spawn = run the program { $program }, outside the sandbox
kiln-plugin-capability-spawn-any = run any program, outside the sandbox
kiln-plugin-capability-net = connect to { $host }
kiln-plugin-capability-net-any = connect to any host on the internet
kiln-plugin-capability-jobs = run background jobs
kiln-plugin-capability-language = add completions, hovers and other language features
kiln-plugin-capability-panels = show panels
kiln-plugin-capability-panels-realtime = run a timer and read keys while its panel is focused
kiln-plugin-capability-viewers = show views of the file types it claims
kiln-plugin-capability-clipboard = copy text you select in its views
kiln-plugin-capability-tasks = add tasks, and run them
# `$server` is a language server's name, as in `lsp:rust-analyzer`.
kiln-plugin-capability-lsp = send requests to the language server { $server }

## The warnings a prompt shows for a plugin's capabilities together.
## `$hosts` and `$programs` are lists, joined by kiln-plugin-and-list.

kiln-plugin-warning-sends-code = It can read your code and send it to { $hosts }.
kiln-plugin-warning-sends-anywhere = Extreme: with net:* it can send your code anywhere, to any host on the internet.
kiln-plugin-warning-changes-what-runs = It can change files the editor runs programs from: project settings, tasks, launch configurations and git hooks.
kiln-plugin-warning-outside-sandbox = It runs { $programs } outside the sandbox, with your permissions.
kiln-plugin-warning-near-wildcard = { $program } is near-wildcard: it can run any code, so granting it is almost process.spawn:*.
kiln-plugin-warning-runs-any-program = Extreme: with process.spawn:* it can run any program as you, outside the sandbox.
# A list of two or more: `$items` is all but the last, joined by ", ".
kiln-plugin-and-list = { $items } and { $last }

## The grants file.

kiln-plugin-grants-file-header =
    # The capabilities you granted each plugin, and the programs its
    # process.spawn grants were bound to. Remove a plugin's table to be asked
    # again when it next loads.
# `$path` is the grants file.
kiln-plugin-grants-io = { $path }: { $reason }
kiln-plugin-grants-unreadable = { $path } isn't a grants file this app understands: { $reason }
# `$grants` are the capabilities asked for, as written.
kiln-plugin-grants-wildcard-not-accepted = granting { $grants } needs its own acceptance of the wildcard
kiln-plugin-grants-program-not-resolved = process.spawn:{ $program } has no program resolved for it
kiln-plugin-grants-program-suspended = process.spawn:{ $program } is suspended until it is granted again
kiln-plugin-grants-program-unbound = process.spawn:{ $program } can't be bound to a program: { $reason }

## The programs process.spawn grants are bound to. `$name` is a program's
## name, quoted where it isn't one.

kiln-plugin-program-not-a-name = { $name } is not a program name: it can't be empty, `.`, `..` or hold a `/`
kiln-plugin-program-not-found = { $name } isn't an executable file in any absolute PATH directory
kiln-plugin-program-unreadable = can't read { $path }: { $reason }
kiln-plugin-program-not-executable = not an executable file
kiln-plugin-program-check-timed-out = checking the program ran past its deadline
kiln-plugin-program-suspended = the program's grant is suspended: { $reason }
kiln-plugin-program-changed = the program changed
kiln-plugin-program-gone = the program is gone

## Running programs (process.spawn).

kiln-plugin-spawn-not-granted = process.spawn:{ $program } is not granted
kiln-plugin-spawn-suspended = process.spawn:{ $program }: { $reason }
# `$deadline` is a duration, as `300ms`.
kiln-plugin-spawn-timed-out = { $program } ran past its { $deadline } deadline and was killed
kiln-plugin-spawn-failed = can't run { $path }: { $reason }

## A plugin's manifest table, `[contributes.plugin]`.

kiln-plugin-manifest-workspace = a workspace extension cannot install a plugin ({ $id })
kiln-plugin-manifest-more-than-one = { $id }: [contributes.plugin] must be a single table
kiln-plugin-manifest-missing-wasm = { $id }: [contributes.plugin] needs a `wasm` string
kiln-plugin-manifest-capabilities-not-strings = { $id }: `capabilities` must be an array of strings
kiln-plugin-manifest-signature-not-string = { $id }: `signature` must be a string
# `$key` is a key of `[contributes.plugin.background]`; `$reason` one of the messages below.
kiln-plugin-manifest-background = { $id }: background `{ $key }`: { $reason }
kiln-plugin-manifest-background-unknown-key = { $id }: unknown key `{ $key }` in [contributes.plugin.background]
kiln-plugin-background-not-a-string = must be a string, such as `256MiB` or `30m`
kiln-plugin-background-malformed = must be a whole number and a unit (KiB, MiB or GiB for sizes, s or m for times)
kiln-plugin-background-too-small = is below the least allowed
kiln-plugin-background-too-large = is too large
# `$declared` and `$ceiling` are whole mebibytes.
kiln-plugin-background-memory-clamped = { $id }: background memory of { $declared } MiB is past what this computer allows, so jobs get { $ceiling } MiB
# `$declared` and `$ceiling` are whole minutes.
kiln-plugin-background-wall-clamped = { $id }: background wall time of { $declared } min is past what this computer allows, so jobs get { $ceiling } min
kiln-plugin-manifest-capability = { $id }: { $reason }
# `$net` is the first `net:` capability as written.
kiln-plugin-manifest-viewers-with-net = { $id }: a plugin with `viewers` can't also have { $net }: a plugin that shows your files can't reach the network
# `$reason` is one of the kiln-plugin-panel-* messages below.
kiln-plugin-manifest-panel = { $id }: [[contributes.plugin.panels]]: { $reason }
kiln-plugin-panel-not-a-table = each entry must be a table
# `$key` is a key of a panel entry.
kiln-plugin-panel-missing = a panel needs a `{ $key }`
kiln-plugin-panel-not-a-string = panel `{ $key }` must be a string
kiln-plugin-panel-empty = panel `{ $key }` must not be empty
kiln-plugin-panel-unknown-key = unknown key `{ $key }`
# `$panel` is the panel id, quoted.
kiln-plugin-panel-bad-id = panel id { $panel } must be ASCII letters, digits, `-` and `_`
# `$dock` is the value, quoted.
kiln-plugin-panel-bad-dock = panel dock { $dock } must be left, right or bottom
kiln-plugin-panel-duplicate = panel { $panel } is declared twice
kiln-plugin-panel-too-many = a plugin may declare at most { $max } panels
kiln-plugin-panel-not-an-integer = panel `{ $key }` must be an integer
kiln-plugin-panel-not-a-bool = panel `{ $key }` must be true or false
# `$value` is as declared; `$min` and `$max` are the ends of the allowed range.
kiln-plugin-panel-tick-out-of-range = panel `tick_ms` of { $value } must be between { $min } and { $max }
# `$panel` is the panel id, quoted; `$capability` is the capability it needs.
kiln-plugin-panel-realtime-without-capability = panel { $panel } declares `tick_ms` or `keys`, which needs the `{ $capability }` capability

# `$id` is the extension's id; `$reason` is one of the kiln-plugin-binding-*
# messages below.
kiln-plugin-manifest-binding = { $id }: [[contributes.plugin.bindings]]: { $reason }
kiln-plugin-binding-not-a-table = each entry must be a table
# `$key` is a key of a binding entry.
kiln-plugin-binding-missing = a binding needs a `{ $key }`
kiln-plugin-binding-not-a-string = binding `{ $key }` must be a string
kiln-plugin-binding-empty = binding `{ $key }` must not be empty
kiln-plugin-binding-unknown-key = unknown key `{ $key }`
# `$keys` is the keys as written in the manifest, quoted.
kiln-plugin-binding-bad-keys = binding keys { $keys } are not keys that can be pressed
# `$context` is the context as written, quoted.
kiln-plugin-binding-bad-context = binding context { $context } is not a context expression
# `$command` is the command as written, quoted.
kiln-plugin-binding-foreign-command = binding command { $command } is not one of this plugin's own commands
kiln-plugin-binding-without-capability = binding keys needs the `{ $capability }` capability
kiln-plugin-binding-duplicate = two bindings share the keys { $keys } and the same context, so one could never run
kiln-plugin-binding-too-many = a plugin may declare at most { $max } key bindings
# `$keys` is the keys as written, quoted. The first keystroke of a plugin
# binding may not be plain typing: see `first_keystroke_is_allowed`.
kiln-plugin-binding-bad-first-keystroke = binding keys { $keys } must start with a function key, or with ctrl or this platform's secondary modifier: plain typing keys, escape, tab, enter and alt-only keys stay with the editor
# `$path` is the `wasm` path, quoted; `$reason` one of the messages below.
kiln-plugin-manifest-wasm-path = { $id }: wasm path { $path }: { $reason }
kiln-plugin-wasm-path-empty = the path is empty
kiln-plugin-wasm-path-backslash = use / in extension paths
kiln-plugin-wasm-path-absolute = must be relative to the extension's directory
kiln-plugin-wasm-path-outside = is outside the extension's directory
kiln-plugin-wasm-path-dir-unreadable = the extension's directory is unreadable
kiln-plugin-wasm-path-missing = no such file
kiln-plugin-wasm-path-not-a-file = is not a file

## The plugin engine and its API version. `$needed` is the version a
## plugin needs, `$host` this host's.

kiln-plugin-no-engine = no plugin engine: { $reason }
kiln-plugin-no-deadline-thread = no thread to enforce plugins' deadlines: { $reason }
kiln-plugin-needs-newer-host = plugin needs API { $needed }, but this host only provides { $host }
kiln-plugin-unsupported-major = plugin needs API { $needed }, but this host ({ $host }) does not support that major

## Loading and running a plugin.

# What unloaded a plugin: `$message` says what happened.
kiln-plugin-unloaded = plugin { $plugin } unloaded, { $reason ->
        [trap] trapped
        [timeout] timed out
        [memory] out of memory
       *[protocol] protocol error
    }: { $message }
# Why a plugin was unloaded, alone.
kiln-plugin-unload-reason = { $reason ->
        [trap] trapped
        [timeout] timed out
        [memory] out of memory
       *[protocol] protocol error
    }
# `$bytes` and `$limit` are sizes in bytes.
kiln-plugin-too-large = plugin { $plugin }: the component is { $bytes } bytes, over the { $limit }-byte limit
kiln-plugin-invalid = plugin { $plugin }: not a component this host runs: { $reason }
kiln-plugin-no-thread = plugin { $plugin }: no thread to run it on: { $reason }
kiln-plugin-init-failed = plugin { $plugin }: init failed: { $reason }
kiln-plugin-call-unloaded = the plugin is unloaded
kiln-plugin-thread-stopped-loading = its thread stopped while loading it
kiln-plugin-thread-stopped = its thread stopped
# A component without an export this host calls: `$export` is its
# interface and name, as `kiln:extension/command-handler@1.0.0#run-command`.
kiln-plugin-no-export = no export { $export }
# `$deadline` is a duration, as `2s`.
kiln-plugin-call-deadline = a call ran past its { $deadline } deadline

## Plugins' commands.

kiln-plugin-already-loaded = plugin { $plugin } is already loaded
kiln-plugin-unloaded-with-requests = plugin { $plugin } was unloaded with an invocation still out
kiln-plugin-was-unloaded = plugin { $plugin } was unloaded
kiln-plugin-command-not-run = { $command } was not run
kiln-plugin-command-builtin = { $id } is a built-in command
kiln-plugin-command-taken = { $id } is already registered by plugin { $owner }
kiln-plugin-namespace-reserved = the { $namespace } namespace is reserved
kiln-plugin-command-plugin-unloaded = { $id }: plugin { $plugin } was unloaded
kiln-plugin-command-plugin-invoking = { $id }: plugin { $plugin } is waiting on a command it invoked
# `$error` and `$reply` are what the plugin returned, as the host reads it.
kiln-plugin-command-returned = { $id }: plugin { $plugin } returned { $error }
kiln-plugin-command-answered = { $id }: plugin { $plugin } answered { $reply }
kiln-plugin-command-failed = { $id }: { $reason }
# `$capability` is the capability's name, `commands`.
kiln-plugin-needs-capability = plugin { $plugin } needs the { $capability } capability to { $action ->
        [register] register commands
       *[invoke] invoke commands
    }
kiln-plugin-register-after-init = plugin { $plugin } registers commands only during init
kiln-plugin-command-outside-namespace = { $id } is outside plugin { $plugin }'s namespace: its commands are { $plugin }.<name>
kiln-plugin-command-args-schema = { $id }: args-schema: { $reason }
kiln-plugin-command-when = { $id }: when: { $reason }
kiln-plugin-command-args = { $id }: args: { $reason }
kiln-plugin-command-deadline = { $id } was not answered before the call's deadline

## Plugins' network requests. `$url` is the URL asked for or reached;
## quoted as the plugin wrote it where it's the URL refused.

kiln-plugin-net-none = the host has no network
kiln-plugin-net-timed-out = { $url } timed out
# `$peer` is the host it reached, `$host` the one asked for.
kiln-plugin-net-wrong-peer = { $url } connected to { $peer }, not { $host }
kiln-plugin-net-too-large = { $url }'s response is over { $limit } bytes
kiln-plugin-net-too-many-redirects = { $url } redirected more than { $limit } times
kiln-plugin-net-redirect-not-https = { $url } redirected to { $next }, which isn't https
kiln-plugin-net-not-a-url = { $url } isn't a URL: { $reason }
kiln-plugin-net-user-name = { $url } has a user name, which isn't sent
kiln-plugin-net-empty-label = { $url } has an empty label in its host
kiln-plugin-net-no-host = { $url } has no host
kiln-plugin-net-not-https = { $url } isn't https (http only to 127.0.0.1 or [::1])
kiln-plugin-net-bad-host = { $url } { $reason }
kiln-plugin-net-not-granted = { $url }: no net:{ $host } grant reaches its host
# `$status` is the response's HTTP status.
kiln-plugin-net-locations = a { $status } response has more than one Location
# `$location` is the redirect's Location, quoted; `$reason` why it's refused.
kiln-plugin-net-bad-redirect = { $url } redirected to { $location }: { $reason }

## Paths between the host and a plugin (`paths`). `$path` is a path a
## plugin named, quoted.

kiln-plugin-path-not-absolute = { $path } isn't absolute: it must start with /
kiln-plugin-path-backslash = { $path } holds a \: a plugin's paths are /-separated
kiln-plugin-path-no-drive = { $path } doesn't start with a drive, as /C:/ does
kiln-plugin-path-dot = { $path } has a . or .. part
kiln-plugin-path-outside-roots = { $path } is outside every folder open to plugins
# Why a host path isn't given to plugins, after "not preopening <path>
# for plugins: ".
kiln-plugin-path-unmapped = { $why ->
        [unc] a network share, which plugins can't reach yet
        [device] a device path, which plugins can't reach
        [long-root] over 260 characters, so it keeps its \\?\ prefix, which plugins can't reach
       *[not-absolute] not an absolute path
    }

## Plugins' secrets.

kiln-plugin-secret-name = a secret's name is 1 to { $max } characters of a-z, 0-9, _ and -
kiln-plugin-secret-value = a secret's value is at most { $max } bytes
# `$path` is the secrets index.
kiln-plugin-secrets-index = couldn't { $action ->
        [lock] lock
        [parse] parse
        [read] read
        [serialize] serialize
       *[write] write
    } the secrets index { $path }: { $reason }

# Settings contributions (src/settings.rs).
kiln-plugin-settings-schema-too-large = the settings schema is over { $max } bytes
kiln-plugin-settings-schema-not-json = the settings schema isn't JSON: { $reason }
kiln-plugin-settings-schema-not-object = the settings schema must be an object with "properties"
kiln-plugin-settings-schema-too-many-keys = the settings schema has more than { $max } keys
kiln-plugin-settings-schema-key = settings key { $key }: { $reason }
kiln-plugin-settings-key-not-object = the declaration must be an object
kiln-plugin-settings-key-keyword = "{ $keyword }" isn't in the supported schema subset
kiln-plugin-settings-key-type = "type" must be string, number, integer, boolean or array of those
kiln-plugin-settings-key-scope = "x-scope" must be "user" or "project"
kiln-plugin-settings-key-secret = "x-secret" must be true or false
kiln-plugin-settings-key-enum = "enum" must be a non-empty list of strings
kiln-plugin-settings-key-default = "default" doesn't fit the key's type
kiln-plugin-settings-key-secret-default = a secret key can't have a default
kiln-plugin-settings-manifest = { $id }: settings schema { $path }: { $reason }
kiln-plugin-settings-manifest-not-string = { $id }: "settings" must be a path to a schema file
kiln-plugin-settings-untrusted = project settings apply only in trusted folders; ignored
kiln-plugin-settings-unknown-key = unknown setting "{ $key }"; ignored
kiln-plugin-settings-type-mismatch = the value of "{ $key }" doesn't fit its type; ignored
kiln-plugin-settings-root-not-open = that root isn't open
kiln-plugin-settings-too-large = the settings are over { $max } bytes
kiln-plugin-settings-key-description = "description" must be a string
kiln-plugin-settings-key-items = "items" must be an object with only a scalar "type"
kiln-plugin-settings-schema-root = the schema's root "{ $keyword }" isn't in the supported subset

## public The two settings problems the plugin host hands to fe-config, which
## positions them in the config problem list at the key in the file (T2094).
## fe-config has no dependency on this crate, so it cannot look them up
## itself; it is given the text and adds the file, line and column.
kiln-plugin-settings-secret-in-file = "{ $key }" is a secret and can't be set in a settings file; ignored
kiln-plugin-settings-not-project = "{ $key }" can't be set per project; ignored

## A plugin's log message cut at the host boundary: what is appended.
kiln-plugin-log-cut = … [{ $dropped } bytes dropped]
