---
task_uid: "01m9b63frwqpy550gckw77r0h6"
task: "T870"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::csv_records passes: quoted fields with doubled quotes, an embedded separator and newline (one record over two rows), CRLF, ragged rows, an empty file, no final newline, tab separators and an unterminated quote give the expected field ranges"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/csv_records.rs imports nothing from gpui, and cargo clippy -p fe-workbench --all-targets -- -D warnings passes"
    required: true
    manual: false
---

# csv_records: an RFC 4180 record reader giving each field's byte range, for csv and tsv, GPUI-free (T2319 part 2) (Mac T2396)

# csv_records: an RFC 4180 record reader with each field's byte range

Part 2 of 3 of CSV and TSV table mode (split from T2319, sized l). A
GPUI-free parser, landable alone: nothing calls it yet. T2319 (table mode)
and T2320 (table view) both read records with it.

## Change

New module `crates/fe-workbench/src/csv_records.rs`, declared `pub mod` in
`src/lib.rs`, no gpui imports.

- `records(text: &str, separator: u8) -> Vec<Record>`, the separator `b','`
  for csv and `b'\t'` for tsv. A `Record` holds its fields' byte ranges in
  `text` (the range covers the quotes of a quoted field; give the unquoted
  value too, or a helper that unescapes `""`), and the buffer rows it spans.
- Quoted fields with `""`, separators and line breaks inside quotes (one
  record over several rows), CRLF and LF, a missing final newline, an empty
  file (no records), ragged rows (records of different lengths). An
  unterminated quote runs to the end of the text, without panicking.
- A `display_width(field)` helper using `unicode-width` (already a
  fe-workbench dependency; wide characters count 2), which table mode uses
  for column widths.

## Tests

New file `crates/fe-workbench/src/tests/csv_records.rs`, declared in
`src/tests/mod.rs`: quotes, `""`, an embedded separator and newline (one
record over two rows), CRLF, ragged rows, an empty file, no final newline,
tsv, an unterminated quote; each checks the exact field ranges.

## Implementation notes

- `csv_records::{records, Record, unquote, display_width}`; nothing calls them yet.
- Reused the `unicode-width` workspace dependency. No existing record reader or
  width helper to extend (the csv tree-sitter grammar only colours columns).
- Lenient where RFC 4180 is silent: text after a closing quote stays in the
  field, an empty line is a one-field record, a lone CR is data.
- `display_width` of a multi-line field is its widest line.
- C2's `cargo clippy -p fe-workbench` failed before this change on
  `unreachable_pub` in `test_support_window.rs` (no `test-support` feature when
  the crate is checked alone); an `allow` on its `mod` in `lib.rs` fixes it.
