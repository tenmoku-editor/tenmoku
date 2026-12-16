---
task_uid: "01m9yq5fd6tmdtnhj0j782fg5n"
task: "T2520"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::line_marks passes: joins, a deleted row, a reload replacing rows, a save making rows disk lines, a restored backup placed by reading the disk, and two buffers of one file, each on a payload other than Breakpoint"
    required: true
    manual: false
  - id: "C2"
    text: "Every breakpoint test passes with no edit to its file: debug_breakpoints, tests::debug_breakpoints, tests::debug_gutter, tests::debug_commands, tests::debug_session and tests::debug_panel; BreakpointStore keeps its public API"
    required: true
    manual: false
---

# line_marks: the breakpoint store's line tracking (anchors, replaced-row diff, saves, restored backups) moved into a store-agnostic module generic over the payload; breakpoints unchanged (bookmarks 1)

# line_marks: the breakpoint store's line tracking, shared

Split from T2324 (bookmarks). Bookmarks must stay on their lines exactly as
breakpoints do (debug_breakpoints.rs module docs: Bias::Right anchors per open
buffer, rows re-read after edits, replaced rows mapped by a line diff, saves
making rows lines on disk, a restored backup placed by reading the disk, two
buffers of one file). Move that tracking out of BreakpointStore into
crates/fe-workbench/src/line_marks.rs, generic over the payload (a breakpoint's
settings, later a bookmark's name/text). BreakpointStore keeps its per-root
sharing, persistence, events and public API, now on line_marks. Nothing
user-visible changes. If the extraction turns out bigger than the tracking
itself, stop and say so. New unit tests in src/tests/line_marks.rs use a
dummy payload; the existing breakpoint tests stay byte-for-byte unchanged.

## Implementation notes

- `line_marks.rs` holds `LineMarks<T>`: per-file marks (line on disk +
  payload), open buffers with right-biased anchors, the kept texts for late
  saves, the replaced-row line diff (`map_rows`), saves, the disk read for a
  buffer first seen dirty, and the watched editors. The code moved as it was
  (`Entry` → `Mark<T>`, `FileBreakpoints` → `FileMarks<T>`, `Open`, `Kept`,
  `Placed`, `Seen`, `Watched`, `map_rows`, `replaces_rows`, `row_anchor`,
  `KEPT_TEXTS`, `read_disk`); its methods are pure and return what happened
  (`Synced { moved, saved }`).
- `LineMarkHost` is the seam for a store entity: it hands out its
  `LineMarks`, hears `marks_moved`/`marks_saved`, and gets
  `attach_editor`/`detach_editor` as default methods that wire the editor
  observers, so the next store (bookmarks) needs no copy of them.
  `BreakpointStore` implements it (`Moved` + notify; schedule a write +
  `Saved`), and its `attach`/`detach` call them. Its public API is unchanged.
- The "did the shown rows change" check compared (row, enabled); it now
  compares (row, payload), payloads being `PartialEq`. For breakpoints that
  can only add a `Moved` event where a buffer now shows a different
  breakpoint on a row with the same enabled state but other conditions.
- `BreakpointStore::read` adds through `LineMarks::add_on_disk`, which
  skips a line already holding one, as before.
- Reused: `disk_sync::canonicalize`, `fe_buffer` anchors and subscriptions,
  `imara_diff` as before. The new tests drive `EditorView`s built from
  `EditorModel::open` directly, with no workbench.
