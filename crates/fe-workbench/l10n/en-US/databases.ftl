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

# Running SQL from a `.sql` editor (sql_run.rs, T2410): `workbench-sql-…`.
# The status bar item of a SQL editor whose file has no connection chosen.
workbench-sql-no-connection = No Connection
# The connection picker's placeholder.
workbench-sql-choose-placeholder = Choose a connection for this file
# Database: Run Statement with the caret where no statement is.
workbench-sql-no-statement = No statement at the cursor
# Database: Open Table with something other than a table or view selected.
workbench-sql-select-table = Select a table or view first

# The results view (query_results_view.rs). Its tab's title; $name is the
# file's or the table's name.
workbench-sql-results-title = Results: { $name }
# The header's state while a statement runs; $seconds is how long, as 1.2.
workbench-sql-results-running = Running… { $seconds } s
workbench-sql-results-cancel = Cancel
workbench-sql-results-cancelled = Cancelled
# A result set's rows: $rows is how many, with thousands grouped, $count the
# same ungrouped, $time how long it took.
workbench-sql-results-rows = { $count ->
    [one] { $rows } row · { $time }
   *[other] { $rows } rows · { $time }
}
# The rows loaded of a result set with more to fetch.
workbench-sql-results-rows-more = { $rows } rows · more
# A statement that returns no rows: how many it changed.
workbench-sql-results-changed = { $count ->
    [one] { $rows } row changed
   *[other] { $rows } rows changed
}
# The statements of a run that return no rows, and the rows they changed.
workbench-sql-results-summary = { $statements ->
    [one] 1 statement
   *[other] { $statements } statements
} changed { $count ->
    [one] { $rows } row
   *[other] { $rows } rows
}
# The header's state when sorted while more rows remain: $state is the
# state.
workbench-sql-results-sorted-loaded = { $state } · sorted the loaded rows
# The engine's message for statement $number of a run of several.
workbench-sql-results-error-at = Statement { $number }: { $message }
# A duration: milliseconds, or seconds as 1.2.
workbench-sql-results-ms = { $ms } ms
workbench-sql-results-seconds = { $seconds } s
# A blob cell: its size.
workbench-sql-results-blob-bytes = <blob { $size } B>
workbench-sql-results-blob-kb = <blob { $size } KB>
workbench-sql-results-blob-mb = <blob { $size } MB>
# The badge while the connection is in a transaction.
workbench-sql-results-in-transaction = In transaction
# The result sets' segments, named to a screen reader, and each segment:
# the statement's number, then its first and last words.
workbench-sql-results-sets = Result sets
workbench-sql-results-set = { $number }: { $first } … { $last }
workbench-sql-results-set-short = { $number }: { $statement }
# The note once a result set has loaded as many rows as it may.
workbench-sql-results-capped = Showing the first { $rows } rows. Export to get them all.
# The note under a result set an earlier statement of a run left with more
# rows: only the run's last statement pages.
workbench-sql-results-cut = Showing the first { $rows } rows. Run the statement alone to see the rest.
# A run whose connection was removed before it started.
workbench-sql-results-connection-gone = The connection was removed
# The results header's ⋯ button, and its menu.
workbench-sql-results-more = More Actions
# The export's line in the header while it writes, and once done: $rows is
# how many rows, with thousands grouped, $count the same ungrouped, $name the
# file's name.
workbench-sql-results-exporting = Exporting… { $count ->
    [one] { $rows } row
   *[other] { $rows } rows
}
workbench-sql-results-exported = Exported { $count ->
    [one] { $rows } row
   *[other] { $rows } rows
} to { $name }
# Export Results… on a statement that writes.
workbench-sql-results-export-not-query = Only queries can be exported
# Export Results… while the connection is in a transaction.
workbench-sql-results-export-transaction = Commit or roll back before exporting
# Export Results… on a result that may depend on what only its connection has.
workbench-sql-results-export-session = Can't export: the result depends on this session's temporary tables, attached databases, settings or counters
# An export that failed: $message is why, the engine's or the system's.
workbench-sql-results-export-failed = Export failed: { $message }

# Read-only and production connections (sql_run.rs, T2411). The refusal in
# the results header: statement $number writes. $kind is its SQL verb, as
# DELETE or DROP TABLE, $article the English article before it (a or an).
workbench-sql-read-only = This connection is read-only: statement { $number } is { $article } { $kind }
workbench-sql-read-only-unknown = This connection is read-only: statement { $number } is an unknown statement
# Turning read-only off while a query runs.
workbench-sql-waiting = Waiting for the running query
# The prompt before writing to a production connection, and its button.
workbench-sql-production-title = Run on production?
workbench-sql-production-run = Run
# A destructive statement it lists: $kind is SQL, $statement its first line.
workbench-sql-production-without-where = { $kind } without WHERE: { $statement }
workbench-sql-production-alter-drop = { $kind } … DROP: { $statement }
workbench-sql-production-destructive = { $kind }: { $statement }
# Statements it doesn't list: $count of them.
workbench-sql-production-more = and { $count } more

# Query History (sql_history.rs, T2413). The picker's placeholder, and its
# status line with nothing run yet, or nothing matching.
workbench-sql-history-placeholder = Search query history
workbench-sql-history-empty = No queries yet
workbench-sql-history-no-match = No matching queries
# A row's outcome: how many rows, more remaining, or that it failed.
workbench-sql-history-rows = { $count ->
    [one] { $rows } row
   *[other] { $rows } rows
}
workbench-sql-history-rows-more = { $rows }+ rows
workbench-sql-history-failed = failed
# Clear Query History's prompt, and its button.
workbench-sql-history-clear-title = Clear the query history?
workbench-sql-history-clear = Clear

# Schema-aware completion in a `.sql` editor (sql_completion.rs, T2414): a
# table's or view's detail in the menu; $count is how many columns it has.
workbench-sql-completion-table = { $count ->
    [one] table · { $count } column
   *[other] table · { $count } columns
}
workbench-sql-completion-view = { $count ->
    [one] view · { $count } column
   *[other] view · { $count } columns
}
