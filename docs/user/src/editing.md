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

### Paste from History

**Clipboard: Paste from History…** (Cmd-Alt-V on macOS, Ctrl-Alt-V
elsewhere) opens a list of the history: pinned entries first, then the
newest first. Each row shows the text's first line, where it came from
(Copy, Cut, `Yank "a`, `Delete "1`, Terminal), its size and how long ago it
was copied. Type to filter the list by the entries' text; the selected
entry's first 20 lines show under the list.

| Key | In the list |
| --- | --- |
| Enter | Paste the entry at every cursor of the editor you opened the list from, as Cmd-V would: one line per cursor when the counts match, and formatted if `editor.format_on_paste` is on. In vim's normal mode it puts the entry as `p` does (below the line if it was copied whole lines), so `p` and `.` repeat it. |
| Shift-Enter | Paste the entry as plain text: not formatted, and in vim mode without touching any register. |
| Alt-P | Pin or unpin the entry. Pinned entries stay at the top and are never dropped to make room. |
| Cmd-Backspace (Ctrl-Backspace elsewhere) | Remove the entry from the history. |

Opened from the terminal or a panel, with no editor to paste into, Enter
and Shift-Enter put the entry on the clipboard instead, moving it to the top
of the history.

**Clipboard: Clear History** empties the history. If any entries are
pinned it asks first: **Clear All** removes them too, **Keep Pinned** keeps
them.
