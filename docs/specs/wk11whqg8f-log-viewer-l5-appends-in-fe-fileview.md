---
task_uid: "01ma2n7ttad6cdjxwk11whqg8f"
task: "T555"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-fileview tests in tests/append.rs: an append grows the view and the index, and a partial last line completes"
    required: true
    manual: false
  - id: "C2"
    text: "tests/append.rs: truncation, copytruncate then regrow, rename-and-create and an in-place rewrite are each Growth::Changed"
    required: true
    manual: false
  - id: "C3"
    text: "tests/append.rs: check still answers Freshness::Changed for an append, so the hex viewer and a viewer not in log mode still offer Reload"
    required: true
    manual: false
  - id: "C4"
    text: "tests/append.rs: a 1000-iteration stress of appends and truncations never panics or misreads"
    required: true
    manual: false
---

# Log viewer L5: appends in fe-fileview: check_growth tells an append (Grew) from a rotation (Changed), grow extends the view and LineIndex::extend the index (Mac T2554)

# Log viewer L5: appends in fe-fileview

Card L5 of the approved log viewer design, docs/decisions/ywp7wcc7qq-log-viewer.md. Read §5 (The append check, Growing in place, The rotation rule), and §9's L5 row: that row's scope and criteria are this card's.

## Change

`FileView`'s atomic length, the kept 4 KiB head and tail, `check_growth` answering `Growth::Grew { len }` for an append and `Growth::Changed` for a rotation, `grow` dropping a stale-short last chunk, and `LineIndex::extend`. `check` and `Freshness` are unchanged. An `append_check` example records its cost in PERF.md.

## The user's rulings (12-17)

The record docs/decisions/ywp7wcc7qq-log-viewer.md (T2550, landed at f04a0066c) is approved as proposed, with its proposed answers:
- Q1: the `log.*` names are aliases of existing theme colours.
- Q2: v1 has no folds in the read-only viewer, as the record says. Viewer folding is undecided and has no card.
- Q3: lnav-installed formats (`~/.lnav/formats/installed/`) are read by default.
- Q4: Plain Text files under a `log` or `logs` directory enter log mode by name.

## Notes from §9

- Every new test goes in a new file. New `src/` test files are declared from an existing test module (`tests/mod.rs`, or a `#[cfg(test)] mod` line in `file_viewer.rs`).
- A new command shifts the command counts in fe-workbench's catalogue tests, and possibly in fe-gpui and fe-editor tests outside this scope: block and ask for scope rather than copy around it.
- A new crate's `Cargo.lock` entry follows the workspace version after each rebase.
- Reuse what the record names (`Spinner`, `Picker`, `Highlight::from_capture`, `DecorationProvider`, the csv_table `REST` pattern, `FsHost`); don't write parallel versions.

## Implementation notes

- **API.** `FileView::check_growth() -> Growth` (`Unchanged`, `Grew { len }`,
  `Changed`), `FileView::grow(new_len) -> Result<(), ReadError>` and
  `LineIndex::extend()`. `check` and `Freshness` keep their contract; `check`
  compares with what was recorded at open or at the last `grow`, so a grown
  view isn't reported changed for bytes it already shows.
- **The kept ends** (`stamp.rs`, `Kept`): the first 4 KiB and the 4 KiB
  before the view's end, read at open and again at each `grow`. `check_growth`
  answers `Grew` only for the same identity, a longer file and both ends
  equal; the same length with a new mtime is `Changed` (only a rewrite gives
  it). `grow` compares the ends again before growing, so a rotation between
  the check and the grow is refused with `ReadError::Changed` and leaves the
  view as it was.
- **The length** is an `AtomicU64`. `grow` drops the stale-short last chunk,
  and `chunk` also re-reads a cached chunk shorter than the view now has at
  its index, since a read that loaded the old length can cache one after the
  grow; `Cache::insert` replaces a shorter copy. `rows_from` clamps to the
  length it loaded, as the chunk can now be longer.
- **The index** resumes from `Scan`'s rows, last `\n` and scanned offset on a
  new `"line index"` thread. The thread reads the view's length after each
  chunk and decides `Complete` under the scan lock, which `extend` also
  takes, so a grow during a running scan is either scanned by that thread or
  seen by `extend`. The stepped-build gate counts running threads instead of
  an `exited` flag, since an old thread can still be returning when `extend`
  starts the next. `FileText::new` takes a complete index's length from
  `Progress::scanned`, not the view's, and `row_for_offset` answers `None`
  past `scanned` in a view grown but not yet extended.
- **PERF.md**: `check_growth` after an append is a 1.8 to 3.5 µs median on
  argon under load ~17 (the design measured 1.6 µs). `extend` is dominated by
  starting its thread on a busy box (about 1 ms waiting for a core), not by
  the scan.
- **Reused:** the crate's `fill`/`read_at` for the kept reads, `Stamp` for the
  identity, the index's `Counter` and gate, `FileText` as the read oracle in
  the tests.
- **Copies to share (follow-up; the shared homes are outside this scope):**
  - The examples' temp-file generator: `examples/first_screen.rs:29`,
    `examples/line_index.rs:29`, and now `examples/append_check.rs:35`. An
    `examples/support/` module (`#[path]`) would hold one, taking the line.
  - The integration tests' "wait until the index stops building" helper:
    `tests/index.rs:90`, the loop in `tests/source.rs:64`, and now
    `tests/append.rs:32`. A `tests/support/mod.rs` would hold it, with the
    `open` helpers of `tests/index.rs:83` and `tests/source.rs:54`.
