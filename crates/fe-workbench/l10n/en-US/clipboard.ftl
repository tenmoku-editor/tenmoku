# fe-workbench's Paste from History picker (clipboard_picker.rs, T2452):
# `workbench-clipboard-…`. What was copied, cut or yanked, newest first.

# The picker's name to a screen reader, and its query's placeholder.
workbench-clipboard-title = Paste from History
workbench-clipboard-placeholder = Search clipboard history
# The picker's status line: nothing recorded yet, the history turned off
# (`clipboard.history = false`), and a query matching nothing.
workbench-clipboard-empty = Nothing copied yet
workbench-clipboard-off = Clipboard history is off
workbench-clipboard-no-match = No matching entries
# Where an entry came from, under its first line. $register is the vim
# register it went to, such as a or 1.
workbench-clipboard-origin-copy = Copy
workbench-clipboard-origin-cut = Cut
workbench-clipboard-origin-yank = Yank
workbench-clipboard-origin-yank-register = Yank "{ $register }
workbench-clipboard-origin-delete = Delete
workbench-clipboard-origin-delete-register = Delete "{ $register }
workbench-clipboard-origin-terminal = Terminal
workbench-clipboard-origin-external = Another app
# An entry's size: $count lines, or for one line, $count characters.
workbench-clipboard-lines = { $count ->
    [one] { $count } line
   *[other] { $count } lines
}
workbench-clipboard-characters = { $count ->
    [one] { $count } character
   *[other] { $count } characters
}
# Under the preview of an entry cut short: $count lines not shown.
workbench-clipboard-more-lines = { $count ->
    [one] +{ $count } more line
   *[other] +{ $count } more lines
}
# In the status bar, once an entry is put on the clipboard (the picker
# opened with no editor to paste into).
workbench-clipboard-copied = Copied to the clipboard
# Clear History with pinned entries asks first; $count is how many.
workbench-clipboard-clear-pinned = { $count ->
    [one] Clear { $count } pinned entry too?
   *[other] Clear { $count } pinned entries too?
}
workbench-clipboard-clear-all = Clear All
workbench-clipboard-keep-pinned = Keep Pinned
