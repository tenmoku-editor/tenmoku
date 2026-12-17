# fe-workbench's Undo Tree panel (undo_tree_panel.rs, T2528):
# `workbench-undo-tree-…`. The active editor's undo history as a tree, as
# nvim's undotree plugin shows it.

workbench-undo-tree-title = Undo Tree
# The list's name to a screen reader.
workbench-undo-tree-list = Undo history
# Shown when the active tab isn't a text editor.
workbench-undo-tree-empty = Open a text file to see its undo tree
# Under the list, in place of a diff, when the selected row is the current
# state's.
workbench-undo-tree-current-state = Current state
# The root's row: the text before the first change kept.
workbench-undo-tree-original = Original
# A change's row: $seq is its change number, counting from 1.
workbench-undo-tree-change = Change { $seq }
# When the change was made: how long ago under a day, else $stamp, the date
# and time.
workbench-undo-tree-time = { $ago ->
        [now] just now
        [minutes] { $count ->
            [one] { $count } minute ago
           *[other] { $count } minutes ago
        }
        [hours] { $count ->
            [one] { $count } hour ago
           *[other] { $count } hours ago
        }
       *[stamp] { $stamp }
    }
# Bytes the change inserted and removed.
workbench-undo-tree-size = +{ $inserted } −{ $removed }
# A row to a screen reader: $change is its change line ("Change 3" or
# "Original"), $time when it was made, then its size, and whether it was
# saved and is the current state.
workbench-undo-tree-row = { $change }, { $time }, { $inserted ->
        [one] { $inserted } byte added
       *[other] { $inserted } bytes added
    }, { $removed } removed{ $saved ->
        [yes] , saved
       *[no] {""}
    }{ $current ->
        [yes] , current
       *[no] {""}
    }
# The root's row to a screen reader.
workbench-undo-tree-row-original = Original{ $saved ->
        [yes] , saved
       *[no] {""}
    }{ $current ->
        [yes] , current
       *[no] {""}
    }
