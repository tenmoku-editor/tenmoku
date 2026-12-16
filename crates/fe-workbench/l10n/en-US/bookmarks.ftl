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
