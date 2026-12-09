# fe-workbench's crash notice (T2122 §4): `workbench-crash-…`. On the
# launch after a crash or a hang, a toast offers to report it on GitHub.

# The toast after a crash. $app is the app's name.
workbench-crash-quit = { $app } quit unexpectedly
# The toast after the app stopped responding. $app is the app's name.
workbench-crash-hang = { $app } stopped responding
# The toast's second line.
workbench-crash-detail = A report was saved. Nothing is sent unless you choose to.
# The toast's button: opens a new GitHub issue, filled in, in the browser.
workbench-crash-report = Report on GitHub…
# The toast's other button.
workbench-crash-dismiss = Dismiss

# The new issue's title after a crash. $message is the panic's message, in
# English.
workbench-crash-issue-title-panic = Crash: { $message }
# The new issue's title after a hang. $seconds is how long it lasted.
workbench-crash-issue-title-hang =
    Hang: the main thread stopped for { $seconds ->
        [one] { $seconds } second
       *[other] { $seconds } seconds
    }
# The issue body's first line, for the user to answer before sending.
workbench-crash-issue-prompt = What were you doing when it happened?
# The heading over the report's details.
workbench-crash-issue-report = Report
# The report's details, a line each. $version is the app's version.
workbench-crash-issue-version = Version: { $version }
# $os is the operating system, $arch the processor.
workbench-crash-issue-os = OS: { $os } ({ $arch })
# $message is the panic's message, in English.
workbench-crash-issue-message = Message: { $message }
# $count is how many times it panicked there, at least 2.
workbench-crash-issue-count =
    Happened { $count ->
        [one] once
       *[other] { $count } times
    } in that run
# $seconds is how long the main thread stopped.
workbench-crash-issue-duration =
    Stopped for { $seconds ->
        [one] { $seconds } second
       *[other] { $seconds } seconds
    }
# Where the full report is. $path is its file, in code quotes.
workbench-crash-issue-full-report = The full report, with where it happened and the stack, is in { $path }. Attach it if you like: it holds no file contents.
# On macOS, the system's crash report. $path is its file, in code quotes.
workbench-crash-issue-ips = macOS also saved { $path }. Attach it too if you like.
# The same two, by their file names alone, when their full paths make the
# page's address too long: the app then shows the report in the system's
# file manager (Finder on macOS). $file is the file's name, in code quotes,
# $app the app's name.
workbench-crash-issue-full-report-named = The full report, with where it happened and the stack, is { $file }, which { $app } has shown in your file manager. Attach it if you like: it holds no file contents.
workbench-crash-issue-ips-named = macOS also saved { $file }, in ~/Library/Logs/DiagnosticReports. Attach it too if you like.
# The heading over the last commands run.
workbench-crash-issue-commands = Last commands
