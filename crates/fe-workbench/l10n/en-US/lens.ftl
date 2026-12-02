# fe-workbench's code lenses (i18n design, T1550): `workbench-lens-…`.

## The test lenses (test_lens.rs): a row above each test, set in the
## design's UI small. The triangle is the run glyph.

# Above a test function: a click runs it.
workbench-lens-run-test = ▷ Run test
# Above a test module or class: a click runs its tests.
workbench-lens-run-tests = ▷ Run tests

## A language server's lenses (lsp_lenses.rs): their titles are the
## server's. What an info toast says when a click can't run one.

# $title is the lens's title, as the server gave it.
workbench-lens-unsupported = { $title }: this command isn't supported
# $title is the lens's title; $error is what went wrong, as the server or
# the client said it.
workbench-lens-failed = { $title }: { $error }

## The test history on a test's lens (test_lens.rs): plain text after
## Run test, from the test's last 8 results.

# $count is how many of its last results there are (at most 8); all passed.
workbench-lens-passed = { $count ->
    [one] passed in the last run
   *[other] passed in the last { $count } runs
}
# $count is how many of its last results there are; all failed.
workbench-lens-failed-all = { $count ->
    [one] failed in the last run
   *[other] failed in the last { $count } runs
}
# It has failed in its last results and its last run passed: set in the
# warning colour.
workbench-lens-flaky = flaky
# Some of its last results failed and some passed, the last one failed:
# $failed of $count (at least two) failed.
workbench-lens-failed-some = failed in { $failed } of the last { $count } runs

## Notebook cells (notebook.rs): a header above each `# %%` cell marker of
## a Python file, the rows of its output under the cell, and what the
## status bar and the toasts say of the file's kernel.

# Above a code cell: a click runs it.
workbench-lens-notebook-run-cell = Run Cell
# Above a code cell: a click runs it and every code cell after it.
workbench-lens-notebook-run-below = Run Below
# After Run Below while the cell waits for those before it.
workbench-lens-notebook-queued = Queued
# After Run Below while the cell runs.
workbench-lens-notebook-running = Running…
# After Run Below once the cell's run ended with an exception.
workbench-lens-notebook-failed = Failed
# $ms is how long the cell's last run took, in milliseconds: 3
workbench-lens-notebook-ms = { $ms } ms
# $seconds is how long the cell's last run took, in seconds, to a tenth: 1.2
workbench-lens-notebook-seconds = { $seconds } s
# The cell's code changed since its output, or the kernel restarted.
workbench-lens-notebook-stale = Stale
# The output shows its first rows only: a click shows them all.
workbench-lens-notebook-show-all = Show all
# In place of the header's items in a folder that isn't trusted: a click
# trusts it.
workbench-lens-notebook-trust = Trust this folder to run cells
# After the header's items, which don't run, in a file never saved; and
# what running a cell there says.
workbench-lens-notebook-save = Save the file to run cells
# The last output row, when rows past the first ones aren't shown.
# $count is how many aren't.
workbench-lens-notebook-more = { $count ->
    [one] … 1 more line
   *[other] … { $count } more lines
}
# An output row: the value of the cell's last expression, as Python's
# repr gives it.
workbench-lens-notebook-out = Out: { $repr }
# An output row where an image was meant to be: it couldn't be decoded, or
# is larger than 8192 by 8192 pixels.
workbench-lens-notebook-image-failed = Image could not be shown
# An output row where an image was: the kernel restarted, and its decoded
# pixels were let go.
workbench-lens-notebook-image-restarted = Image cleared by the kernel restart
# An output row: an image the run sent past the 8 MiB each may be.
workbench-lens-notebook-image-too-big = Image dropped: over 8 MiB
# An output row: images the run sent past the 20 it may show.
workbench-lens-notebook-image-too-many = Image dropped: more than 20 images in one run
# The status bar's item while the active editor's file has a kernel.
workbench-lens-notebook-kernel-idle = Kernel: idle
workbench-lens-notebook-kernel-busy = Kernel: busy
workbench-lens-notebook-kernel-dead = Kernel: dead
# A toast: the file's kernel ended by itself. $file is the file's name;
# $status is one of the three below.
workbench-lens-notebook-revoked = The Python kernel for { $file } stopped: its folder is no longer trusted
workbench-lens-notebook-died = The Python kernel for { $file } stopped ({ $status })
# $code is the kernel process's exit code: 1
workbench-lens-notebook-exit-code = exit code { $code }
# $signal is the number of the signal that ended the kernel process: 9
workbench-lens-notebook-exit-signal = signal { $signal }
workbench-lens-notebook-exit-unknown = no exit status
# A toast: the kernel couldn't start. $file is the file's name; $error is
# what went wrong, as the system said it.
workbench-lens-notebook-start-failed = Couldn't start Python for { $file }: { $error }
# Why the kernel couldn't start: there's nowhere to put its script.
workbench-lens-notebook-no-state-dir = no state folder to keep the kernel script in
