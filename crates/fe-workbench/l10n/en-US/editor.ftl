# fe-workbench's editor gutter text (i18n design, T1549): `workbench-editor-…`.

## Provenance (provenance_column.rs): who wrote each row, in the annotation
## column left of the line numbers. An agent's rows have no entry: they draw
## as the change bar's dotted agent lane.

# The entry on rows you wrote.
workbench-editor-provenance-you = You
# The entry on rows the language server's edits wrote.
workbench-editor-provenance-lsp = LSP
# The entry on rows the formatter wrote.
workbench-editor-provenance-format = Format
# Resting on an entry of yours.
workbench-editor-provenance-written-by-you = Written by you
# Resting on another author's entry; $author is the entry's text: a tool's or
# the host's name.
workbench-editor-provenance-written-by = Written by { $author }

## Lane marks (lane_marks.rs): a proposal's lane chip, in its blocks' header
## rows before Accept and Reject. $lane is the lane's number.

# Its hunks in the editor are all pending.
workbench-editor-lane-pending = lane { $lane } · pending
# Its hunks in the editor are all stale: none can be accepted.
workbench-editor-lane-stale = lane { $lane } · stale
# Some of its hunks in the editor are stale ($count), the rest pending.
workbench-editor-lane-conflicts =
    { $count ->
        [one] lane { $lane } · { $count } conflict
       *[other] lane { $lane } · { $count } conflicts
    }

## The editor's right-click menu (editor_menu.rs): its items' titles, which
## have no category, unlike the commands' titles in the palette.

workbench-editor-menu-go-to-definition = Go to Definition
workbench-editor-menu-peek-definition = Peek Definition
workbench-editor-menu-go-to-implementation = Go to Implementation
workbench-editor-menu-find-references = Find References
workbench-editor-menu-peek-references = Peek References
workbench-editor-menu-rename = Rename Symbol
workbench-editor-menu-format-document = Format Document
workbench-editor-menu-format-selection = Format Selection
workbench-editor-menu-cut = Cut
workbench-editor-menu-copy = Copy
workbench-editor-menu-paste = Paste
workbench-editor-menu-copy-path = Copy Path
workbench-editor-menu-copy-reference = Copy Reference
workbench-editor-menu-code-actions = Code Actions…
workbench-editor-menu-run-test = Run Test
workbench-editor-menu-run-tests = Run Tests
workbench-editor-menu-toggle-breakpoint = Toggle Breakpoint
workbench-editor-menu-annotate-blame = Annotate with Git Blame
workbench-editor-menu-hide-blame = Hide Git Blame
workbench-editor-menu-ask-about-selection = Ask Agent About Selection
workbench-editor-menu-ask-about-line = Ask Agent About This Line

## Emmet: Expand Abbreviation (emmet.rs), as a notice.

# Nothing before the caret is an abbreviation Emmet expands there.
workbench-editor-emmet-nothing = No abbreviation to expand
# The editor can't be changed.
workbench-editor-emmet-read-only = Can't expand an abbreviation: the editor is read-only

## Emmet: Wrap with Abbreviation (emmet_wrap.rs).

# The prompt's empty field.
workbench-editor-emmet-wrap-placeholder = Abbreviation
workbench-editor-emmet-wrap-read-only = Can't wrap in an abbreviation: the editor is read-only
workbench-editor-emmet-wrap-multiple = Can't wrap more than one selection in an abbreviation
workbench-editor-emmet-wrap-nothing = Nothing to wrap: select text, or put the caret on a line with some
# Emmet wraps in HTML and JSX, not in CSS or inside a string or a tag.
workbench-editor-emmet-wrap-nowhere = Can't wrap in an abbreviation here: Emmet wraps markup
# The abbreviation can't wrap the text; {$error} says why.
workbench-editor-emmet-wrap-failed = Can't wrap in that abbreviation: { $error }
# The text changed while the prompt was open.
workbench-editor-emmet-wrap-stale = The text changed while the prompt was open, so nothing was wrapped

## Emmet's item in the completion menu (emmet.rs).

# Shown as the item's detail; Emmet is a product name.
workbench-editor-emmet-completion = Emmet Abbreviation
