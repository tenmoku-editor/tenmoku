# Vim mode

> Status: stub

The Vim emulation: modes, motions, operators, registers and how to turn it on or off.

## Emmet

In insert mode, Tab after an [Emmet abbreviation](editing.md#emmet) expands
it. In normal and visual mode Tab is vim's own.

Known limit: the expansion is an edit of its own, not typed text, so it
starts a new insert session. `.` then repeats only what you typed after the
expansion, not the abbreviation or what it expanded to.
