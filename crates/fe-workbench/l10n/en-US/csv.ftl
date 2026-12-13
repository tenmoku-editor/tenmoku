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
# A column header's accessible name, with how the column sorts.
workbench-csv-table-sorted-ascending = { $name }, sorted ascending
workbench-csv-table-sorted-descending = { $name }, sorted descending
workbench-csv-table-unsorted = { $name }, not sorted
# A row's accessible name: its line in the file.
workbench-csv-table-row = Row { $line }
# A cell's accessible name: its column's name, its text and its row's line.
workbench-csv-table-cell = { $header }: { $text }, row { $line }
