# Editing

> Status: stub

Everyday editing: tabs and splits, search and replace, multiple cursors, and navigation.

## Clipboard history

Tenmoku keeps a history of the text you put on the clipboard: what you copy
or cut in an editor or a text field, and, in vim mode, every yank, delete and
change, with the register it went to (`"0`, `"a`, `"1`, `"-`, `"+` and the
rest; `"_` writes nothing, so nothing is recorded). Copying text that's already
in the history moves it to the top instead of adding it again. Masked fields,
such as passwords, are never recorded.

The history is kept in memory only and is gone when Tenmoku quits. It holds
the newest 100 texts of up to 512 KiB each by default: set
[`clipboard.history_max_entries` and `clipboard.history_max_entry_kb`](reference/settings.md#clipboard)
to change that, or `clipboard.history = false` to turn it off, which also
empties it. These are in your own settings file only; a project's file can't
set them.
