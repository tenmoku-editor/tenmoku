---
task_uid: "01m96g1dxkacpfgbh29yr2gwmj"
task: "T842"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "F15: when a current frame lays out only blocks (an expanded block taller than the viewport), the visible-only check reconciles against the intersecting blocks and the rows actually laid out: off-screen comments below the block stay unrendered and the visible block keeps its block exception; a stale or absent frame keeps today's fallback. Tested in reading_mode_tests.rs with a large file"
    required: true
    manual: false
  - id: "C2"
    text: "F17: the reconciliation attempt count resets when reconciliation settles and a layout change starts a new episode, still bounding consecutive oscillating rebuilds; a test with more than six width changes at the same top and height shows the visible comment set rendered and off-screen ones unrendered after each"
    required: true
    manual: false
  - id: "C3"
    text: "the fe-workbench reading_mode tests pass and clippy --all-targets is clean"
    required: true
    manual: false
---

# Reading mode: a viewport-filling block and repeated width changes keep the visible-only reconciliation right (T703 review F15, F17)

Follow-ups from the review of T703 (reading mode), carried at approval with findings_override (review 01m93wwd669kdn5djdfg9gcm05). Both are medium.

- F15 crates/fe-workbench/src/reading_mode.rs:1383 (also :1385, :1401): the visible-only check still includes off-screen comments when a rendered block occupies the entire viewport. Such a frame has no laid-out text rows, so `current` is false and the fallback treats a whole viewport-height range of buffer rows as visible even though they are below the block; the visible block itself is also excluded from the block exception.
  fix: distinguish a current frame containing only blocks from a stale or absent frame; in the former, reconcile against the intersecting blocks and the rows actually laid out. Add a large-file test with an expanded block taller than the viewport.
- F17 crates/fe-workbench/src/reading_mode.rs:1335 (also :1332): the reconciliation budget accumulates across successful reconciliations and resets only when the top row, viewport height or fold count changes. Repeated width changes at the same top and height can each change Markdown wrapping and the visible comment set; after six rebuilds later changes leave stale off-screen comments rendered or visible ones unrendered.
  fix: reset the attempt count when reconciliation settles and start a new episode when layout changes, keeping a bound on consecutive oscillating rebuilds. Test repeated width changes that keep the viewport top and height.

## Implementation notes

- F15: `docs_in_view` treats a frame covered by one comment's block, still
  above the top row, as current and returns just the intersecting blocks'
  comments. The put-the-view-back step of a large file's rebuild now keeps how
  far into a block the view was (`Top`), since `top_buffer_line` reports the
  row below the block.
- F17: the build count resets once the comments rendered agree with those in
  view in a settled frame, and on a change of layout, width included.
- Carried F27: a standalone `require(...)` statement counts as an import.
- Reused: the `in_view` test helper (now `in_view_of`), `long_comments_*`'s
  `click`, and `test_support::rebuild`.
- Review F1: a host's scroll leaves the last frame's geometry, so block
  geometry counts only while the scroll is the one that frame was laid out at
  (`Reading::framed`), for both checks above.
