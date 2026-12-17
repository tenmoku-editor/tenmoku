# fe-workbench's CSV and TSV table mode (csv_table.rs, T2319): `workbench-csv-…`.

# Said once per editor when a file has over 50,000 records or 10 MB, so its
# columns aren't lined up.
workbench-csv-too-large = Table mode is off for files this large

# The table view (csv_table_view.rs, T2320): a read-only grid of a csv or
# tsv file beside it.

# Its tab's title: the file's name, `people.csv (Table)`.
workbench-csv-table-title = { $name } (Table)
# The toolbar's check box: the first record names the columns.
workbench-csv-table-header = First Row Is Header
# The toolbar's filter field's placeholder and accessible name.
workbench-csv-table-filter = Filter
# The toolbar's count of the rows the filter keeps, of all the rows;
# `$shown` and `$total` come with their thousands grouped, `$count` is
# `$total` as a number.
workbench-csv-table-rows =
    { $count ->
        [one] { $shown } of { $total } row
       *[other] { $shown } of { $total } rows
    }
# The toolbar's note on a file with more records than the grid shows.
workbench-csv-table-capped = Showing the first { $shown } of { $total } records
# The heading of the column of line numbers.
workbench-csv-table-line = Line
# The toolbar's note on a table shown in its file's place whose file is
# read-only, so its cells can't be edited.
workbench-csv-table-read-only = Read-only
# Said on the status bar when a cell's edit is refused: edits in the text
# since the table was read removed the cell's field.
workbench-csv-table-field-changed = The field changed in the text; edit it again
