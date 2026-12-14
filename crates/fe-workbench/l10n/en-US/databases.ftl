# fe-workbench's Databases panel (databases_panel.rs, T2408):
# `workbench-databases-…`. The user's saved database connections and their
# schemas.

workbench-databases-title = Databases
# The panel's empty state, and its button.
workbench-databases-empty = No databases yet
workbench-databases-add-sqlite = Add SQLite Database…
# The open panel's button, choosing the file to add.
workbench-databases-add-button = Add
# A chosen file that isn't a SQLite database; $name is its file name.
workbench-databases-not-sqlite = Not a SQLite database: { $name }
# A database command run with nothing selected in the panel.
workbench-databases-select-first = Select a connection first
# Shown under a connection while its schema is read.
workbench-databases-loading = Loading…
# The headings under a connection, and under a table.
workbench-databases-tables = Tables
workbench-databases-views = Views
workbench-databases-columns-heading = Columns
workbench-databases-indexes = Indexes
workbench-databases-triggers = Triggers
# A table's detail: $count is how many columns it has.
workbench-databases-columns = { $count ->
    [one] { $count } column
   *[other] { $count } columns
}
# A connection's badge.
workbench-databases-read-only = read-only
workbench-databases-production = production
# The rename field's placeholder.
workbench-databases-new-name = Connection name
# The header's ⋯ button, and its menu.
workbench-databases-more = More Actions
# A database command in a remote window.
workbench-databases-remote = Databases aren't available in remote windows yet
