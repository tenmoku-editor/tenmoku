---
task_uid: "01ma4an9978ffg009kqnkyw256"
task: "T2581"
rev: 1
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-gpui/src/element/decorations_shown_tests.rs: with a row wider than 64 KiB scrolled right so only bytes past 64 KiB show, the provider is asked for ranges covering the shown text, not byte 0 onward; with a fold hiding more rows than log_mode's MAX_CALL_ROWS, rows after the fold are asked for"
    required: true
    manual: false
  - id: "C2"
    text: "crates/fe-workbench/src/tests/log_mode_shown.rs: a log file in log mode keeps level colours on a long row scrolled past 64 KiB and on rows after a fold hiding more than MAX_CALL_ROWS rows"
    required: true
    manual: false
  - id: "C3"
    text: "Existing fe-gpui decoration tests and fe-workbench log mode tests pass unchanged"
    required: true
    manual: false
---

# Decoration queries cover only the shown slices: a log row scrolled past 64 KiB and rows after a large fold get styled (T2556 F1)

Follow-up of T2556 (Log viewer L3) review finding F1, carried at round 1 by the lead.

fe-gpui asks a DecorationProvider for decorations over the frame's whole unwrapped rows: crates/fe-gpui/src/element.rs (~2039) and crates/fe-gpui/src/element/decorations.rs (~220) query first.start..last.end, where RowLayout start/end cover whole unwrapped rows. A provider can't see horizontal scroll or folds. So log mode (crates/fe-workbench/src/log_mode.rs ~248-254), which styles at most ~64 KiB per row and MAX_CALL_ROWS rows per call, leaves a long row plain once it is scrolled past its first 64 KiB, and leaves rows plain after a fold that hides more than MAX_CALL_ROWS rows.

Fix: query decorations per run of shown slices (RowLayout::shown(), chunked the way view.rs shown_text chunks them) instead of one bounding range, so every provider gets the text actually on screen. log_mode.rs then styles exactly what is asked, sharing its frame budget across the runs. Existing providers must keep their output for unscrolled, unfolded views.

## Implementation notes

- A run bridges folds of up to 256 hidden rows and 64 KiB in all, and splits
  only past that: the existing
  `providers_are_asked_once_for_a_folded_frame` requires one query across a
  small fold, and C3 keeps it unchanged.
- `decorations::shown_runs` overlaps the chunking of `shown_text`
  (crates/fe-gpui/src/view.rs:2211). view.rs is out of scope and the two now
  differ on small folds, so nothing was factored out.
- The doc of `DecorationProvider::decorations`
  (crates/fe-editor/src/decorations.rs:230) still says it is called once a frame
  with the shown range; it is now called once per run of shown slices.
- A long row shaped from past its start is also asked for an empty range at its
  start, so gutter marks and row backgrounds anchored there stay. One anchored
  in the middle of the unshaped part is no longer returned.
- Providers aren't told of frames, so log mode shares a frame's budget among
  calls that move forward in one version within 1 ms of each other.
- T2556 F3 fixed: a diff whose sides have no path is named by its tab's.
- T2571 F1 and F2 fixed: cursive glyphs are blanked by byte index rather than
  made see-through, and the overlay is placed per visual run. The tests are unit
  tests of those two helpers in element.rs; no test renders an emoji or
  right-to-left cursive span, as tests/cursive_faces.rs is out of scope.
- Reused: `overlaps`, the existing test support `draw_frame` and the
  `reassigned_underline` workbench helpers.
