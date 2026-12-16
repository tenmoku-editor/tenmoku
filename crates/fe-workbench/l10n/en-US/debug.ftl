# fe-workbench's debugger (docs/decisions/r1b9dw3g0g-debugger.md):
# `workbench-debug-…`.

## Launch configurations (launch_defs.rs): the names detection gives them.

# One per Cargo binary target: $bin is the binary's name.
workbench-debug-launch-detected-bin = Debug { $bin }
# A main class jdtls found: $class is its name, simple (App) unless two
# share it.
workbench-debug-launch-detected-java = Debug { $class }
# The same, where two of jdtls's projects have the class: $project is
# jdtls's name for this one's.
workbench-debug-launch-detected-java-in = Debug { $class } ({ $project })
# For the Python file in the active editor.
workbench-debug-launch-current-file = Debug current file

## A launch file's problems (launch_defs.rs), as the Problems panel lists
## them. $file is .tenmoku/launch.toml or .vscode/launch.json; $key a key
## as the file writes it.

# $problem is one of the messages below.
workbench-debug-launch-file-problem = { $file }: { $problem }
# $entry is the configuration's name, or its place in the file: #2.
workbench-debug-launch-entry-problem = { $file }, configuration { $entry }: { $problem }
workbench-debug-launch-not-an-array = `launch` has to be an array of tables: [[launch]]
workbench-debug-launch-json-not-object = not a JSON object
workbench-debug-launch-not-array = `{ $key }` isn't an array
workbench-debug-launch-unknown-key = unknown key `{ $key }`, ignored
workbench-debug-launch-ignored-key = `{ $key }` isn't supported, ignored
workbench-debug-launch-platform-not-object = `{ $key }` isn't an object, ignored
workbench-debug-launch-repeated-name = repeats an earlier configuration's name, left out
# A launch.json configuration named like one in $file, the launch file.
workbench-debug-launch-shadowed = { $file } has a configuration of this name, which is used instead
# An entry that's left out: $problem is why, one of the entry problems
# below.
workbench-debug-launch-left-out = { $problem }, left out
workbench-debug-launch-not-a-table = not a table
workbench-debug-launch-not-an-object = not an object
workbench-debug-launch-missing = no `{ $key }`
workbench-debug-launch-empty-name = an empty name
workbench-debug-launch-not-string = `{ $key }` isn't a string
workbench-debug-launch-not-boolean = `{ $key }` isn't a boolean
workbench-debug-launch-not-strings = `{ $key }` isn't an array of strings
workbench-debug-launch-not-table = `{ $key }` isn't a table
workbench-debug-launch-not-object = `{ $key }` isn't an object
# An adapter_args value JSON can't carry: $key is its path, such as
# adapter_args.when or adapter_args.list[2].
workbench-debug-launch-not-json = `{ $key }` has no JSON form: a date, a time, or an infinite or NaN number
workbench-debug-launch-unknown-request = unknown request `{ $request }`, not launch or attach
workbench-debug-launch-unknown-console = unknown console `{ $console }`, not integrated or internal
workbench-debug-launch-cwd-outside = cwd `{ $cwd }` is outside the project root
workbench-debug-launch-env-bad-name = `{ $name }` can't name an environment variable
workbench-debug-launch-env-not-string = env `{ $name }` isn't a string
# An attach's process: $key is `pid` or launch.json's `processId`.
workbench-debug-launch-bad-pid = `{ $key }` isn't a process id or a pick
# A key that's only an attach's, on a launch: $key is pid, host or port.
workbench-debug-launch-attach-key = `{ $key }` is for an attach, so a launch ignores it
# A key that's only a launch's, on an attach: $key is args, env, console,
# or stop_on_entry (stopOnEntry in launch.json).
workbench-debug-launch-launch-key = `{ $key }` is for a launch, so an attach ignores it

## Why a listed configuration can't start (launch_defs.rs).

# A configuration that's listed but can't start: $problem is why, one of
# the messages below.
workbench-debug-launch-cannot-start = { $problem }, so it can't be started
# An attach that names no process: $key is `pid` (launch.toml) or
# `processId` (launch.json), $pick what picks one: "pick" or
# ${command:pickProcess}.
workbench-debug-launch-attach-no-pid = attach needs `{ $key }`: a process id, or { $pick } to pick one
workbench-debug-launch-attach-remote = attaching by host and port isn't supported yet
workbench-debug-launch-attach-java = the java adapter attaches by host and port, which isn't supported yet
# $kind is a launch.json configuration's `type`, as written.
workbench-debug-launch-no-adapter-for-type = no adapter for type `{ $kind }`
# $adapter is a launch file configuration's `adapter`, as written.
workbench-debug-launch-no-adapter-named = no adapter named `{ $adapter }`
# $task is the configuration's pre-launch task's label.
workbench-debug-launch-task-not-found = pre-launch task `{ $task }` not found
# $variable is the whole reference, such as ${command:pickProcess}.
workbench-debug-launch-variable-unsupported = { $variable } isn't supported
workbench-debug-launch-variable-unknown = unknown variable { $variable }
# Expanding a configuration's variables as it starts.
workbench-debug-launch-variable-no-editor = { $variable } needs an active editor
workbench-debug-launch-variable-no-home = { $variable } needs a home folder

## The breakpoint store (debug_breakpoints.rs): its state file's problems,
## said in a toast.

# The state file couldn't be read: it's left as it is until the next
# change replaces it. $file is its path; $error why, as the system or
# the JSON parser gives it, or the message below.
workbench-debug-breakpoints-unreadable = Breakpoints in { $file } can't be read, and the next change replaces them: { $error }
workbench-debug-breakpoints-not-an-object = not a JSON object
# $error is why, as the system gives it.
workbench-debug-breakpoints-save-failed = Breakpoints can't be saved: { $error }

## Debug sessions (debug_session.rs, card D7).

command-debug-start = Debug: Start Debugging
command-debug-stop = Debug: Stop
command-debug-rerun_last = Debug: Rerun Last Session
command-debug-show_log = Debug: Show Adapter Log

# Starting a configuration in a folder that isn't trusted, and the toast's
# button.
workbench-debug-untrusted = Trust this folder to debug its programs
workbench-debug-trust-folder = Trust Folder
# $name is the configuration's; $why the reasons it can't start, from the
# launch configuration messages above, joined by semicolons.
workbench-debug-cannot-start = { $name } can't start: { $why }
# Resolving or launching failed: the toast's detail says why.
workbench-debug-cant-start = Can't start { $name }
# The pre-launch task, by its label, exited with a code other than 0: the
# session doesn't start.
workbench-debug-pre-launch-failed = Pre-launch task { $label } failed
# A detected Cargo configuration's build named no program: $bin is the
# binary target's name.
workbench-debug-cargo-no-artifact = cargo built no program named { $bin }
# $language is the configuration's language, or the adapter it names.
workbench-debug-no-adapter-for = no debug adapter for { $language }
# $adapter is the adapter's name; $hint how to get it.
workbench-debug-adapter-not-found = { $adapter } isn't installed: { $hint }
# A session that failed: the toast's detail says why. $name is the
# configuration's.
workbench-debug-session-failed = The debug session { $name } failed
# A remote session whose adapter's stream had a gap, or whose relay dropped
# (DAP can't resync). $host is the host as typed.
workbench-debug-connection-lost = Debug session ended: the connection to { $host } was lost
# The adapter, by its name, went away by itself mid-session.
workbench-debug-adapter-exited = The debug adapter { $adapter } exited
# Linux refused to let the debug adapter trace the program. $scope is
# Yama's kernel.yama.ptrace_scope, as /proc/sys/kernel/yama/ptrace_scope has it.
workbench-debug-ptrace-refused = Linux didn't let the debugger trace the program: kernel.yama.ptrace_scope is { $scope }. At 1 a debugger can launch programs; 2 needs CAP_SYS_PTRACE, and 3 forbids tracing.
workbench-debug-ptrace-refused-unknown = Linux didn't let the debugger trace the program, which kernel.yama.ptrace_scope may forbid.
# Linux refused to let the debug adapter attach to process $pid. $scope is
# as above.
workbench-debug-attach-ptrace-refused = Linux didn't let the debugger attach to process { $pid }: kernel.yama.ptrace_scope is { $scope }. At 1 a debugger can attach only to programs it launched, so attaching to another needs ptrace_scope 0 or CAP_SYS_PTRACE; 2 needs CAP_SYS_PTRACE, and 3 forbids tracing.
workbench-debug-attach-ptrace-refused-unknown = Linux didn't let the debugger attach to process { $pid }, which kernel.yama.ptrace_scope may forbid: at 1 a debugger can attach only to programs it launched.
# An attach starting with no process picked.
workbench-debug-attach-no-process = no process to attach to was picked
# macOS refused to let the debug adapter attach to the program.
workbench-debug-signing-refused = macOS didn't let the debugger attach to the program: one built with the hardened runtime needs the com.apple.security.get-task-allow entitlement, as Xcode's Debug configurations add.
# What the adapter is told when its runInTerminal asks, on Windows, for
# variables to be removed from the program's environment: $names, joined
# by commas.
workbench-debug-env-unremovable = can't remove { $names } from the program's environment on Windows
# What the adapter is told when its runInTerminal can't be run.
workbench-debug-session-over = the debug session is over
workbench-debug-terminal-didnt-start = the terminal didn't start

## Session changes, said to a screen reader.

# $line is the stopped frame's line, from 1.
workbench-debug-stopped-at-line = Stopped at line { $line }
workbench-debug-running = Running
workbench-debug-session-ended = Session ended

## What the commands say.

workbench-debug-none-run = No debug session has run yet
workbench-debug-not-running = No debug session is running
# Rerunning a configuration the launch files no longer have.
workbench-debug-config-gone = There's no configuration { $name } any more
# The protocol log's tab.
workbench-debug-log-title = Debug Adapter Log
# A debuggee tab's failure toast: start its configuration afresh.
workbench-debug-debuggee-rerun = Rerun
# The button, with its accessible name, beside a debuggee tab.
workbench-debug-debuggee-rerun-session = Rerun Debug Session
# A request that failed while the session carries on: a Continue, a step,
# a breakpoint update. The toast's detail says why. $name is the
# configuration's.
workbench-debug-request-failed = The debug session { $name } couldn't do what was asked

## The process picker (process_picker.rs), which an attach with
## pid = "pick" shows as it starts.

workbench-debug-process-picker-title = Attach to Process
workbench-debug-process-picker-placeholder = Pick a process to attach to…
workbench-debug-process-picker-reading = Reading processes…
workbench-debug-process-picker-none = No processes of yours to attach to
# The system's list of processes couldn't be read: $error says why.
workbench-debug-process-picker-failed = Couldn't list processes: { $error }
# A process's id, as a screen reader reads its row.
workbench-debug-process-picker-pid = process { $pid }

## The configuration picker (debug_session/picker.rs).

workbench-debug-picker-placeholder = Start debugging…
workbench-debug-picker-reading = Reading launch configurations…
# Where a detected configuration comes from, in its row.
workbench-debug-picker-detected = detected
# A configuration that can't start: $source is where it's from; $why the
# reasons, joined by semicolons.
workbench-debug-picker-blocked = { $source } · { $why }
# $file is .tenmoku/launch.toml.
workbench-debug-picker-none = No launch configurations: add one to { $file }

## A session as a run (debug_runs.rs, runs_panel.rs) and as an operation.

# The status bar's operation while a session launches: $name is the
# configuration's.
workbench-debug-operation = Debugging { $name }
# A debug run's one line in the Runs panel.
workbench-debug-run-starting = Starting…
workbench-debug-run-running = Running
workbench-debug-run-stopped = Stopped
# A run's note when the adapter went away by itself.
workbench-debug-run-adapter-exited = The debug adapter exited
# A debug run's accessible name: its configuration, status and age.
workbench-debug-run-row-name = Debug session { $title }, { $status }, { $age }

## Java through jdtls (debug_java.rs). Each is a failed start's detail.

# java-debug wasn't found: the hint at the end of what a failed start says.
workbench-debug-java-no-jar = Java debugging needs java-debug, which Tenmoku doesn't include, and it wasn't found. Install the Debugger for Java extension in VS Code, or java-debug-adapter with Mason, or set debug.adapters.java.path to its com.microsoft.java.debug.plugin jar.
# No jdtls runs for the folder: $root is the folder.
workbench-debug-java-no-jdtls = Java debugging goes through jdtls, and none is running for { $root }. Open one of its Java files, let jdtls start, and try again.
# jdtls runs without java-debug, as it started before java-debug was
# found: $root is the folder.
workbench-debug-java-restart = jdtls for { $root } started without java-debug, which it loads only as it starts. Restart it (lsp.restart in one of its Java files), then try again.
# The user's [lsp.servers.jdtls] initialization_options can't take
# java-debug.
workbench-debug-java-options-not-table = java-debug can't be added to jdtls: [lsp.servers.jdtls] initialization_options isn't a table. Make it one, then restart jdtls.
workbench-debug-java-bundles-not-list = java-debug can't be added to jdtls: the bundles in [lsp.servers.jdtls] initialization_options aren't a list. Make them one, then restart jdtls.
# jdtls was given java-debug and still lacks its command: $jar is the jar,
# $command the command.
workbench-debug-java-not-loaded = jdtls has no { $command }: it didn't load java-debug from { $jar }.
# A step's failure: $error is what jdtls said.
workbench-debug-java-main-class-failed = jdtls couldn't list the main classes: { $error }
workbench-debug-java-classpath-failed = jdtls couldn't resolve the classpath of { $class }: { $error }
workbench-debug-java-start-failed = jdtls couldn't start java-debug: { $error }
# What jdtls answered wasn't what was asked for: $command is the command.
workbench-debug-java-bad-answer = jdtls's answer to { $command } wasn't one Tenmoku can read.
workbench-debug-java-no-main-class = jdtls found no main class to debug. Name one with mainClass.
# $file is the source file named as mainClass.
workbench-debug-java-file-no-main = jdtls lists no main class in { $file }. Name the class with mainClass.
# $classes are the classes, joined by commas.
workbench-debug-java-main-classes = jdtls found several main classes: { $classes }. Name one with mainClass.

## A breakpoint's menu, a right click on its row's line number
## (debug_gutter.rs).

workbench-debug-menu-add-breakpoint = Add Breakpoint
workbench-debug-menu-disable-breakpoint = Disable Breakpoint
workbench-debug-menu-enable-breakpoint = Enable Breakpoint
workbench-debug-menu-remove-breakpoint = Remove Breakpoint

## Stepping and breakpoint commands (debug_session/commands.rs, card D8).

command-debug-continue = Debug: Continue
command-debug-pause = Debug: Pause
command-debug-step_over = Debug: Step Over
command-debug-step_into = Debug: Step Into
command-debug-step_out = Debug: Step Out
command-debug-restart = Debug: Restart
command-debug-run_to_cursor = Debug: Run to Cursor
command-debug-start_with_args = Debug: Start with Arguments…
command-debug-show_session = Debug: Show Session…
command-debug-toggle_breakpoint = Debug: Toggle Breakpoint
command-debug-toggle_breakpoint_enabled = Debug: Enable or Disable Breakpoint
command-debug-remove_all_breakpoints = Debug: Remove All Breakpoints

# A breakpoint command, or run to cursor, with no file's editor active.
workbench-debug-no-file = Put the caret in a file first
# Enable or Disable Breakpoint on a line that has none.
workbench-debug-no-breakpoint-here = There's no breakpoint on this line

# Start with Arguments' prompt: its input, then its one row.
workbench-debug-args-placeholder = Arguments for the program…
# $args is what was typed, as typed.
workbench-debug-args-start = Start debugging with { $args }
workbench-debug-args-none = Start debugging with no extra arguments
# The typed arguments open a quote they don't close.
workbench-debug-args-unclosed = Close the quote to start debugging
# The typed arguments end in a backslash outside quotes, which escapes
# nothing.
workbench-debug-args-trailing-escape = Finish the escape at the end, or remove the backslash, to start debugging
# Show Session's picker, over the window's sessions.
workbench-debug-session-placeholder = Debug sessions
# Marks the row of the session the toolbar, the panels and the console
# follow, when there are several (a start's and its child sessions).
workbench-debug-session-followed = current
# A child session's name, when the adapter that asked for it gave none.
workbench-debug-child-session = { $parent } (child)

## The floating debug toolbar (debug_toolbar.rs): its buttons' names, each
## its tooltip too, then its session label's accessible name.

workbench-debug-toolbar-continue = Continue
workbench-debug-toolbar-pause = Pause
workbench-debug-toolbar-step-over = Step Over
workbench-debug-toolbar-step-into = Step Into
workbench-debug-toolbar-step-out = Step Out
workbench-debug-toolbar-restart = Restart
workbench-debug-toolbar-stop = Stop Debugging
# $name is the session's configuration; $line the stopped frame's line,
# from 1.
workbench-debug-toolbar-session-starting = Debug session: { $name }, starting
workbench-debug-toolbar-session-running = Debug session: { $name }, running
workbench-debug-toolbar-session-stopped = Debug session: { $name }, stopped
workbench-debug-toolbar-session-stopped-at = Debug session: { $name }, stopped at line { $line }

## The Debug tool window of the bottom panel (debug_panel.rs, card D9).

command-debug-frame_up = Debug: Select Caller Frame
command-debug-frame_down = Debug: Select Callee Frame
command-debug-show_panels = Debug: Toggle Debug Tool Window

# Its tab in the bottom panel, its rail button's tooltip and name.
workbench-debug-panel-title = Debug
# The rail button's dot while a session is stopped.
workbench-debug-panel-rail-stopped = Debug, stopped
workbench-debug-panel-tab-variables = Variables
workbench-debug-panel-tab-breakpoints = Breakpoints
workbench-debug-panel-tab-console = Console
# The trees' accessible names.
workbench-debug-panel-call-stack = Call stack
workbench-debug-panel-watch-tree = Watch
workbench-debug-panel-variables = Variables
workbench-debug-panel-breakpoints = Breakpoints
# The Watch tree's heading.
workbench-debug-panel-watch = Watch
# The Add watch input's placeholder and accessible name.
workbench-debug-panel-add-watch = Add a watch expression
# A watch's ✕ button; $expression is the watch.
workbench-debug-panel-remove-watch = Remove watch { $expression }
# A watch whose evaluation failed: $error is the adapter's message.
workbench-debug-panel-watch-failed = ✕ { $error }
workbench-debug-panel-watch-failed-name = { $expression }, error: { $error }

# Empty states.
workbench-debug-panel-not-debugging = Not debugging.
workbench-debug-panel-start = Start Debugging…
workbench-debug-panel-running = Running. Pause to see variables and the call stack.
# A session starting, or not stopped since it began.
workbench-debug-panel-waiting = Waiting for the program to stop.
workbench-debug-panel-no-variables = No variables in this frame.
workbench-debug-panel-loading = Loading…

# A thread row: $name is the thread's, $reason why it stopped (breakpoint,
# step, pause, exception, entry), as the adapter says.
workbench-debug-panel-thread-stopped-reason = { $name } · stopped: { $reason }
workbench-debug-panel-thread-stopped = { $name } · stopped
workbench-debug-panel-thread-paused = { $name } · paused
# A thread the adapter hasn't named; $id is its id.
workbench-debug-panel-thread = Thread { $id }
# A frame row's place, faint at its right: $file is the file's name.
workbench-debug-panel-frame-place = { $file }:{ $line }
# A frame row's accessible name: $function, its file's name and line.
workbench-debug-panel-frame-name = { $function }, { $file } line { $line }
workbench-debug-panel-frame-name-current = { $function }, { $file } line { $line }, current frame
workbench-debug-panel-frame-name-no-source-current = { $function }, current frame
# Said when a frame is selected: $index of $count, from the top.
workbench-debug-panel-frame-selected = Frame { $index } of { $count }: { $function }, line { $line }

# A variable row's accessible name: its name, type and value.
workbench-debug-panel-variable-name = { $name }, { $kind }, { $value }
workbench-debug-panel-variable-name-untyped = { $name }, { $value }
# The row under a node's first children; $count is how many more it shows.
workbench-debug-panel-show-more = Show { $count } more

# The Breakpoints tab.
workbench-debug-panel-exception-filters = Exception filters
workbench-debug-panel-no-filters = Exception filters show when a session starts.
workbench-debug-panel-no-breakpoints = No breakpoints. Click a line number or press F9.
# A file's group: $path relative to the root, $count its breakpoints.
workbench-debug-panel-file-name = { $path }, { $count ->
        [one] { $count } breakpoint
       *[other] { $count } breakpoints
    }
# A breakpoint row: its line, and its checkbox's accessible name.
workbench-debug-panel-line = line { $line }
workbench-debug-panel-breakpoint-name = Breakpoint, { $file } line { $line }
# setExceptionBreakpoints failed after a filter was turned on or off.
workbench-debug-exception-filters-failed = The debugger didn't take the exception filters
# The row under a thread's frames that fetches more; $count is how many.
workbench-debug-panel-show-more-frames = { $count ->
        [one] Show { $count } more frame
       *[other] Show { $count } more frames
    }
# The same row when the adapter doesn't say how many frames there are.
workbench-debug-panel-show-more-frames-unknown = Show more frames

## The title bar's run widget debugging (run_widget_debug.rs, card D8b).

# The label's accessible name with a launch configuration chosen: $name is
# its name.
workbench-debug-run-config = Debug configuration: { $name }
# The button that starts the configuration chosen, and the one that shows
# the configuration picker with a task chosen.
workbench-debug-run-debug = Debug
workbench-debug-run-debug-pick = Debug…
# The Debug button's tooltip when the configuration can't start: $why is
# what stops it, in launch_defs' words.
workbench-debug-run-blocked = Can't debug: { $why }
# The label's tooltip, once the root has launch configurations, and the
# picker it opens: its placeholder and its two groups' headings.
workbench-debug-run-choose = Choose Task or Configuration…
workbench-debug-run-choose-placeholder = Choose task or configuration…
workbench-debug-run-tasks = Tasks
workbench-debug-run-configs = Debug configurations
# The session label's tooltip and the menu it opens: its name, its
# placeholder and its items (with workbench-debug-run-choose).
workbench-debug-run-session-menu = Session Menu
workbench-debug-run-session-placeholder = Debug session
workbench-debug-run-show-debugger = Show Debugger
workbench-debug-run-show-log = Show Adapter Log
# The session menu's item for Show Session's picker, while there are
# several sessions (a start's and its child sessions).
workbench-debug-run-switch-session = Switch Session…

## The Debug tool window's Console tab (debug_panel/console.rs, card D10).

command-debug-show_console = Debug: Toggle Debug Console

# The output list's accessible name.
workbench-debug-console-output = Console output
# The input's placeholder, and its accessible name with no frame selected.
workbench-debug-console-placeholder = Evaluate an expression
# The input's accessible name: $frame is the selected frame's function.
workbench-debug-console-input-name = Evaluate in { $frame }
# With no session to evaluate in: the empty state, and the input's place.
workbench-debug-console-no-session = Start a session to evaluate expressions.
# An evaluation's first row: what was evaluated, after the prompt.
workbench-debug-console-echo = › { $expression }
# A result's accessible name and announcement: $value is the adapter's
# text for it, $kind its type.
workbench-debug-console-result-name = { $value }, { $kind }
# A failed evaluation's accessible name and announcement: $error is the
# adapter's message.
workbench-debug-console-failed-name = Error: { $error }
# Output rows' accessible names: an empty line, a line of the program's
# error stream and one the adapter marks important; $text is the line.
workbench-debug-console-blank = Blank line
workbench-debug-console-stderr-name = { $text }, error output
workbench-debug-console-important-name = { $text }, important

## Hover evaluation (debug_hover.rs, card D11).

command-debug-evaluate = Debug: Evaluate Selection
command-debug-hover = Debug: Show Value at Cursor

# The last line of a value's children when there are more than the popover
# lists: $count is how many are left out.
workbench-debug-hover-more = { $count ->
        [one] … { $count } more
       *[other] … { $count } more
    }
workbench-debug-hover-not-stopped = The program isn't stopped
workbench-debug-hover-unsupported = This debug adapter can't evaluate for hovers
workbench-debug-hover-nothing = No identifier here to evaluate
workbench-debug-hover-no-frame = The stopped thread has no frame in this file
# $error is the adapter's message.
workbench-debug-hover-failed = Couldn't evaluate: { $error }

## Debug Test at Cursor (debug_test.rs, card D13): the command, the test
## lens's item and the failure detail's button that start it, and why one
## can't.

command-debug-test_at_cursor = Debug: Debug Test at Cursor
# The test lens's item after Run test: a click debugs the test under it.
workbench-debug-test-lens = Debug
# The test failure detail's button, beside Ask an agent.
workbench-debug-test-failure = Debug this test
# A Go test, which only delve's test mode can debug, not yet supported.
workbench-debug-test-go-needs-delve = Go tests need delve
# A Rust test in a module both the package's library and its binary could
# hold, so which test binary to debug can't be told: $name is the test's
# name, such as adds.
workbench-debug-test-which-target = Can't tell whether { $name } is in the library or a binary, so there's no one test binary to debug
# The test build exited 0 without naming the test's executable: $name is
# the test's name, such as tests::adds.
workbench-debug-test-no-artifact = The build named no test executable for { $name }
# The failed test's function wasn't found under the folder, in the
# package and target its run recorded: $name is the test's name, such as
# tests::adds; $binary its test binary's, such as p or p::api.
workbench-debug-test-not-found = Can't find { $binary }'s test { $name } in this folder
# More than one place in the folder is the failed test: $name and $binary
# as above.
workbench-debug-test-ambiguous = More than one test in this folder could be { $binary }'s { $name }, so it can't be told which to debug

## Extensions' debug adapters (debug_consent.rs, card D15): why a start of
## one is refused, as the "can't start" toast's detail says. $adapter is
## the adapter's name.

# What the adapter runs (its program, arguments, environment or a file of
# the extension's they name) changed since the user allowed it.
workbench-debug-consent-changed-since = { $adapter } changed since you allowed it to start, so it doesn't start until you allow it again.
workbench-debug-consent-snapshot-missing = { $adapter } isn't started: the copy of its package you allowed is missing or changed.
workbench-debug-consent-not-granted = { $adapter } comes from an extension, and you haven't allowed it to start.

## An extension's debug adapter's consent prompt (lsp_consent_prompt.rs), with
## the lines of a language server's (extensions.ftl). $name is the
## extension's name.

workbench-debug-consent-question = Allow { $name } to run a debug adapter?
# Some of what the adapter runs can't be read, so the prompt has no Allow.
workbench-debug-consent-unverifiable-question = { $name } can't be allowed to run a debug adapter
workbench-debug-consent-header =
    Extension: { $id } { $version }, licensed { $license }
    From: { $dir }
    Debug adapter: { $adapter }
workbench-debug-consent-languages = Languages: { $languages }
# Before what it runs: its command, arguments and environment are as they were.
workbench-debug-consent-files-changed = This extension's files changed since you allowed it.
workbench-debug-consent-footer = It runs with your permissions, outside any sandbox. Don't Allow keeps it from running and isn't asked again until what it runs changes.
workbench-debug-consent-unverifiable-footer = Not everything it runs can be read, so it can't be allowed. Don't Allow keeps it from running and isn't asked again until what it runs changes.
