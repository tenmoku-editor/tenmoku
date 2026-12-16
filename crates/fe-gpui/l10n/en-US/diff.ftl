# The diff view's hunk headers (docs/design/design-system.md, Review diff).

## A hunk's header row: the symbols around it, outermost first and joined by
## ›, then how many rows it removes and adds.

gpui-diff-hunk-header =
    { $count ->
        [one] { $symbol } · { $count } change
       *[other] { $symbol } · { $count } changes
    }
# With no symbol around it.
gpui-diff-hunk-changes =
    { $count ->
        [one] { $count } change
       *[other] { $count } changes
    }
# A hunk the syntax diff finds only layout changed in: indentation, line
# breaks, spacing.
gpui-diff-hunk-formatting = { $symbol } · Formatting only
# With no symbol around it.
gpui-diff-formatting-only = Formatting only

## The header's switch between the line diff and the syntax diff.

# The switch's name, for a screen reader.
gpui-diff-mode = Diff mode
gpui-diff-mode-lines = Lines
gpui-diff-mode-syntax = Syntax
# In the header when Syntax is on but the syntax diff can't be done: the
# line diff shows instead.
gpui-diff-syntax-unavailable =
    { $reason ->
        [no-language] Syntax diff unavailable: no language for this file
        [too-large] Syntax diff unavailable: file too large
        [parse-failed] Syntax diff unavailable: the file couldn't be parsed
        [too-many-errors] Syntax diff unavailable: too many syntax errors
        [too-complex] Syntax diff unavailable: too many changes
       *[timed-out] Syntax diff unavailable: took too long
    }
# What navigation said, then why the syntax diff isn't shown.
gpui-diff-status-and-syntax = { $said } · { $syntax }
