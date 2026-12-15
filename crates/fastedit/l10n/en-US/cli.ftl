### The command line (src/cli.rs): `--help` and its errors.
### Flag names and the `tenmoku:` prefix stay as they are; only the system
### locale chooses the language, and output carries no isolation marks.

# `--help`'s text, without its last newline.
fastedit-cli-usage =
    Tenmoku, a code editor.

    Usage: tenmoku [options] [--] [path[:line[:column]] ...]
           tenmoku --diff <left> <right>

    Each path opens as a tab, in order, the last one active; a path that doesn't
    exist is a new file, which saving creates. The first folder is the project
    root, or with no folder, the first file's folder. Lines and columns count
    from 1. A file really named a:1 opens as itself. --diff compares two files,
    the left one read-only, in the window on the right one's folder.

    Options:
      -d, --diff        Compare two files
          --new-window  Open in a new window on the path's folder
          --wait        Wait until the files' tabs have closed, then exit
          --perf        Measure startup and scrolling on the file, print, and quit
      -h, --help        Print this help
      -V, --version     Print the version
          --            Treat everything after it as a path

# An unknown flag. $flag is the flag as typed.
fastedit-cli-unknown-flag = unknown flag { $flag }

# A flag that takes a path, given without one. $flag is the flag as typed.
fastedit-cli-missing-value = { $flag } needs a path

# One of --perf's own flags without --perf. $flag is the flag as typed.
fastedit-cli-perf-only = { $flag } only works with --perf

# --diff given other than two paths. $count is how many it was given.
fastedit-cli-diff-count = --diff compares two files, not { $count }

# A --diff path that's a remote location's ssh:// text. $path is as typed.
fastedit-cli-diff-remote = --diff can't compare { $path }: it isn't a local file

# A --diff path where nothing is. $path is the absolute path.
fastedit-cli-diff-missing = --diff can't compare { $path }: no such file

# A --diff path that's a folder. $path is the absolute path.
fastedit-cli-diff-folder = --diff can't compare { $path }: it's a folder

# A --diff path that's neither a file nor a folder: a FIFO, a device or a
# socket. $path is the absolute path.
fastedit-cli-diff-special = --diff can't compare { $path }: it isn't a regular file
