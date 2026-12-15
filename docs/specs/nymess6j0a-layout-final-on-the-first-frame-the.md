---
task_uid: "01m8tdq33c11mf12nymess6j0a"
task: "T2286"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-gpui tests/gutter_width_stable.rs: a 999-row file given a 1000th row by Enter keeps the gutter's width and the text's x origin unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "Deleting rows from 1000 back to 999, and undo and redo across that line, keep the gutter's width while the file stays open"
    required: true
    manual: false
  - id: "C3"
    text: "fe-display Gutter tests: the digits reserved for 89, 90, 899, 900, 8999 and 9000 rows are 3, 3, 3, 4, 4 and 5; files under 900 rows keep today's width, so no screenshot golden changes (none of their files has 900 to 999 or 9000 to 9999 rows)"
    required: true
    manual: false
  - id: "C4"
    text: "Soft wrap's width follows the reserved gutter, so typing past row 999 doesn't rewrap"
    required: true
    manual: false
---

# Layout final on the first frame: the gutter reserves the next digit from 90% of the row count's next power of ten and never narrows while a file is open, so typing past row 999 doesn't move the text (motion 5, T2119)

# Gutter width stable (T2119 motion 5)

Parent spec: T2119, rule 5 (layout is final on the first frame).
`fe_display::Gutter::numbers_width` sizes the line numbers' column for the
current row count (at least 3 digits), so the text jumps right by an em when a
file grows past 999 rows and back when it shrinks.

- Reserve the next digit once the row count reaches 90% of the next power of
  ten (900 rows reserve 4 digits, 9000 reserve 5).
- Per view, keep the widest width reserved since the file was opened: deleting
  rows never narrows the gutter while the file is open.
- Soft wrap's width follows the reserved gutter.

Files under 900 rows keep today's width, so goldens stay as they are.

## Implementation notes

- `Gutter::reserved_digits` (fe-display) is the 90% rule; the new
  `Gutter::digits` field is the floor a view keeps (`EditorView::gutter_digits`,
  raised each prepaint, never lowered), used for both soft wrap and the frame.
- At the design's widths (`gutter_columns`), the numbers column already holds 4
  digits, so 999 to 1000 rows moved nothing before this change either; 9999 to
  10000 is where it showed. The tests cover both, and the 1000-row cases only
  guard against regressions.
- Reused `Gutter`, `DrawnGutter` and `fe_test_support::draw_then_park`.
