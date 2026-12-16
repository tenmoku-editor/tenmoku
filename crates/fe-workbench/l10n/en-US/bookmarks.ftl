# fe-workbench's bookmarks (bookmarks.rs, T2521): `workbench-bookmarks-…`.
# Lines of the project's files the user marked, optionally named, shown in
# the gutter and saved per project.

# A bookmark command run on an untitled file, a file outside the project
# folder, or in a window with no project folder.
workbench-bookmarks-outside = Only files in the project folder can be bookmarked
# The gutter glyph's tooltip and accessible name: unnamed, and named
# ($name is the bookmark's name).
workbench-bookmarks-glyph = Bookmark
workbench-bookmarks-glyph-named = Bookmark: { $name }
# Add Named Bookmark…'s prompt: its placeholder, its row with a name typed
# ($name), and its row with none, which leaves or makes the bookmark
# unnamed.
workbench-bookmarks-name-placeholder = Bookmark name
workbench-bookmarks-name-as = Bookmark as '{ $name }'
workbench-bookmarks-name-none = Bookmark without a name
# Clear All Bookmarks' question, $count being how many there are, and its
# buttons.
workbench-bookmarks-clear-all-question = { $count ->
    [one] Clear the project's bookmark?
   *[other] Clear all { $count } of the project's bookmarks?
}
workbench-bookmarks-cancel = Cancel
workbench-bookmarks-clear-all-button = Clear All
# The state file can't be read ($file, $error) or written ($error).
workbench-bookmarks-unreadable = Can't read the bookmarks in { $file }: { $error }
workbench-bookmarks-not-an-object = not a JSON object
workbench-bookmarks-save-failed = Can't save the bookmarks: { $error }

## Going to bookmarks (bookmarks.rs and bookmarks_picker.rs, T2522)

# Next Bookmark or Previous Bookmark with no bookmark to go to: none, or
# only those of files gone from the disk.
workbench-bookmarks-none-to-go-to = No bookmarks to go to
# Go to Bookmark…'s placeholder.
workbench-bookmarks-picker-placeholder = Go to bookmark
# A pick whose file is gone from the disk ($file is its path).
workbench-bookmarks-picker-gone = { $file } is gone from the disk

## The Explorer's Bookmarks view (bookmarks_view.rs, T2325)

# In place of the rows: in a window with no project folder, and with no
# bookmarks yet.
workbench-bookmarks-view-no-root = Open a folder to keep bookmarks
workbench-bookmarks-view-none = No bookmarks
workbench-bookmarks-view-none-hint = Toggle Bookmark marks the caret's line
# In place of the rows when the filter matches none.
workbench-bookmarks-view-no-matches = No bookmarks match
# The filter's placeholder, while typing filters the rows.
workbench-bookmarks-view-filter = Filter bookmarks
# After a deleted file's name in its group's row.
workbench-bookmarks-view-deleted = (deleted)
# A group's accessible name: $file is the file's path, $count how many
# bookmarks it has.
workbench-bookmarks-view-group = { $count ->
    [one] { $file }, { $count } bookmark
   *[other] { $file }, { $count } bookmarks
}
# A bookmark row's accessible name: $label is its name, or its line's
# text, $file its file's path and $line its line.
workbench-bookmarks-view-row = { $label }, { $file } line { $line }
# The header's count's accessible name ($count is how many there are), and
# its Collapse All button.
workbench-bookmarks-view-count = { $count ->
    [one] { $count } bookmark
   *[other] { $count } bookmarks
}
workbench-bookmarks-view-collapse-all = Collapse All
# A bookmark's right-click menu.
workbench-bookmarks-view-rename = Rename
workbench-bookmarks-view-remove = Remove
workbench-bookmarks-view-copy = Copy Path:Line
