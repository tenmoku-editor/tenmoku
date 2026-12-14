# The Search panel (search_panel.rs) and the project-wide replace behind it
# (search_replace.rs): its fields, toggles, header actions, status lines,
# the Replace All prompt, and why a file was left as it was.

## The fields

workbench-search-placeholder = Search
workbench-search-replace-placeholder = Replace
workbench-search-include-placeholder = files to include
workbench-search-exclude-placeholder = files to exclude

## Toggles and buttons: their accessible names, shown in their tooltips

workbench-search-match-case = Match Case
workbench-search-whole-word = Match Whole Word
workbench-search-regex = Use Regular Expression
# The braces toggle: the query is a structural pattern, code with
# metavariables such as `$X`, matched against files' syntax trees.
workbench-search-structural = Structural Search
# The chip after the toggles with Structural on, naming the pattern's
# language: its tooltip, and its menu's accessible name.
workbench-search-language = Pattern Language
workbench-search-language-menu = Pattern Language
workbench-search-details = Toggle Search Details
# The chevron at the left of the query that shows and hides the replace field.
workbench-search-toggle-replace = Toggle Replace
# The `AB` toggle in the replace field: each replacement takes the case of
# the match it replaces.
workbench-search-preserve-case = Preserve Case
workbench-search-replace-all = Replace All
# A result row's button: replace in that file or folder.
workbench-search-replace-in-row = Replace
# A result row's button: take that file or folder out of the results.
workbench-search-dismiss = Dismiss

## The dock header's actions: tooltips

workbench-search-refresh = Refresh
workbench-search-clear = Clear Search Results
workbench-search-view-as-list = View as List
workbench-search-view-as-tree = View as Tree
workbench-search-expand-all = Expand All
workbench-search-collapse-all = Collapse All

## The empty state, when nothing matched

workbench-search-empty-heading = No results
workbench-search-empty-hint = Try a different query, or loosen the filters.

## The status line under the fields

workbench-search-no-folder = No folder open
workbench-search-searching = Searching…
# `$message` is the glob that didn't parse, `$glob`, and why.
workbench-search-bad-glob = Invalid glob { $glob }: { $message }
# Search stopped at its limit of `$max` results.
workbench-search-truncated =
    { $max ->
        [one] Showing the first result
       *[other] Showing the first { $max } results
    }
workbench-search-no-results = No results
# The `$results` found in `$files` files.
workbench-search-summary =
    { $results ->
        [one]
            { $files ->
                [one] 1 result in 1 file
               *[other] 1 result in { $files } files
            }
       *[other]
            { $files ->
                [one] { $results } results in 1 file
               *[other] { $results } results in { $files } files
            }
    }
workbench-search-replacing = Replacing…
workbench-search-cannot-read-folder = Can't read the project folder

## Replace All's prompt

# `$occurrences` matches in `$files` files, replaced with `$template`.
workbench-search-confirm-replace =
    { $occurrences ->
        [one]
            { $files ->
                [one] Replace 1 occurrence across 1 file with “{ $template }”?
               *[other] Replace 1 occurrence across { $files } files with “{ $template }”?
            }
       *[other]
            { $files ->
                [one] Replace { $occurrences } occurrences across 1 file with “{ $template }”?
               *[other] Replace { $occurrences } occurrences across { $files } files with “{ $template }”?
            }
    }
workbench-search-confirm-detail = Files that aren't open are saved, and can't be undone.
workbench-search-confirm-ok = Replace
workbench-search-confirm-cancel = Cancel

# The detail above, `$detail`, with structural matches a rewrite would break.
workbench-search-confirm-detail-flagged =
    { $matches ->
        [one] { $detail } 1 match is skipped, as its rewrite would break the syntax.
       *[other] { $detail } { $matches } matches are skipped, as their rewrites would break the syntax.
    }

## The status line after a replace

# In place of Replace All's prompt, when nothing would be replaced.
workbench-search-all-flagged =
    { $matches ->
        [one] Nothing to replace: the match's rewrite would break the syntax
       *[other] Nothing to replace: all { $matches } rewrites would break the syntax
    }

workbench-search-replaced-nothing = Replaced nothing
workbench-search-replaced =
    { $occurrences ->
        [one]
            { $files ->
                [one] Replaced 1 occurrence in 1 file
               *[other] Replaced 1 occurrence in { $files } files
            }
       *[other]
            { $files ->
                [one] Replaced { $occurrences } occurrences in 1 file
               *[other] Replaced { $occurrences } occurrences in { $files } files
            }
    }
# The message above, and the files left as they were: `$skipped` is a list of
# workbench-search-skipped-file.
workbench-search-with-skipped = { $message }; skipped { $skipped }
# A file left as it was, `$rel` from the project folder, and `$why`.
workbench-search-skipped-file = { $rel } ({ $why })

## Why a file was left as it was

workbench-search-why-moved = the project folder has moved
workbench-search-why-outside = it isn't in the project
workbench-search-why-gone = it no longer exists
workbench-search-why-left-project = it's no longer in the project
workbench-search-why-not-regular = it's no longer a regular file
workbench-search-why-unsupported = can't check it on this system
workbench-search-why-changed = it changed on disk since it was read
workbench-search-why-cannot-tell = can't tell whether it changed
workbench-search-why-binary = it's binary
workbench-search-why-unreadable = can't read it: { $error }
workbench-search-why-not-saved = not saved: { $error }
# `$label` is the file's encoding.
workbench-search-why-invalid = it isn't valid { $label }: { $error }
workbench-search-why-unwritable = it can't be written as { $label }: { $error }
# `$why` is one of the reasons above, for a file replaced in its open editor.
workbench-search-why-not-in-editor = { $why }: saved, but not in its editor

# Structural replace: the file's other matches were replaced.
workbench-search-why-flagged =
    { $matches ->
        [one] 1 match whose rewrite would break the syntax
       *[other] { $matches } matches whose rewrites would break the syntax
    }
# Structural replace: `$language` is the pattern's, as its chip names it.
workbench-search-why-not-parsed = { $language } couldn't parse it in time
# Replacing one structural match, whose line no longer holds it.
workbench-search-why-match-changed = the match changed since the search

## Structural search: a result row's extra lines, and why a pattern didn't compile

# After a match row whose match runs on past its first line.
workbench-search-more-lines =
    { $lines ->
        [one] +1 line
       *[other] +{ $lines } lines
    }
# Under the pattern field: `$reason` is one of the reasons below, and `$line`
# and `$column`, from 1, where in the pattern it went wrong.
workbench-search-pattern-error = { $reason } (line { $line }, column { $column })
workbench-search-pattern-empty = The pattern is empty
# `$language` is the pattern's language, as its chip names it.
workbench-search-pattern-syntax = The pattern doesn't parse as { $language }
workbench-search-pattern-metavar-not-a-node = A metavariable here doesn't stand for one node
workbench-search-pattern-mixed-metavar = A name is used both as $NAME and as $$$NAME
workbench-search-pattern-unknown-constraint = This where line isn't a constraint
workbench-search-pattern-unbound-metavar = This constraint names a metavariable the pattern doesn't have
workbench-search-pattern-invalid-regex = This regex isn't a valid regular expression
workbench-search-pattern-varying-repeats = Only one repeated name may follow a choice of $$$ metavariables
workbench-search-pattern-parse-failed = { $language } couldn't parse the pattern
# A match row's Replace button's accessible name, shown in its tooltip.
workbench-search-replace-match = Replace Match
# After a match's rewrite that would break its file's syntax.
workbench-search-rewrite-flagged = breaks the syntax, skipped
# Under the replace field: `$reason` is one of the reasons below (or that a
# name is used both ways, above), and `$column`, from 1, where in it.
workbench-search-rewrite-error = { $reason } (column { $column })
workbench-search-rewrite-unknown-metavar = The pattern has no metavariable of this name
workbench-search-rewrite-anonymous-metavar = A name starting with _ captures nothing to replace with
workbench-search-pattern-no-language = { $language } isn't installed
# The status line of a remote window's Search panel with Structural on:
# structural search scans this machine's files, not the host's.
workbench-search-structural-remote = Structural search isn't available in remote windows yet

## Ask the Codebase (ask_picker.rs): a picker ranking the project's code for
## a question. While the index builds its status line reuses
## workbench-navigation-indexing.

workbench-search-ask-placeholder = Ask a question about the code
# The status line with nothing typed yet.
workbench-search-ask-hint = Ask a question or type some words, such as: where do we retry requests
# The index stopped adding files at its memory limit: `$count` files are in it.
workbench-search-ask-capped = Index limited to { $count ->
        [one] { $count } file
       *[other] { $count } files
    }
workbench-search-ask-none = No code matches the question

## Commands

# Its title in the palette and the Keyboard Shortcuts editor; the other search
# commands' are in commands.ftl.
command-search-toggle_structural = Toggle Structural Search
