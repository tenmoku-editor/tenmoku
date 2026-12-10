---
task_uid: "01m9cd76vezvvnarxjxeapwfn1"
task: "T2434"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-workbench test restore_makes_the_buffer_the_version passes: the buffer becomes the selected save's text, dirty, one undo step from before"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests restore_on_now_is_refused and buffer_edited_meanwhile_restores_nothing pass"
    required: true
    manual: false
  - id: "C3"
    text: "history.restore_local and timeline.restore both call one restore_version helper; the existing local_history_view tests pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-workbench passes; docs/user/src/reference/commands.md lists timeline.restore"
    required: true
    manual: false
---

# Timeline: Restore This Version makes the file any point's text as one undoable edit, sharing Local History's restore

# Timeline: Restore This Version turns the file into any point's text as one undoable edit

Part 5 of the file timeline (design-timeline.md). In a Timeline tab, **Restore
This Version** (a button at the strip's right, and `timeline.restore` "File:
Restore Timeline Version") makes the live buffer the chosen point's text as one
undoable user edit, replacing only the rows that differ so carets and folds stay
where the text does, the buffer left unsaved. That is exactly what
`history.restore_local` does for a local history diff, so this card factors that
code into one helper both commands call, rather than writing a second restore.

## What to build

- In `crates/fe-workbench/src/local_history_view.rs`, split
  `restore_local_history` (line 399) into the lookup and a
  `pub(super) fn restore_version(&mut self, diff: Entity<DiffView>, window, cx)`
  that does the rest unchanged: read the left side's text and the right's text
  and version, `restore_edits` on the background executor, refuse with the
  existing "changed meanwhile" toast if the right buffer moved on, else apply as
  one `Origin::User` edit in `with_transaction_aside`, `note_edits_since`, focus
  the right editor. `history.restore_local` calls it with `active_history_diff`'s
  diff; its behaviour and tests are unchanged.
- `timeline.restore` (`workbench_commands.rs`, context `DiffView`): with the
  active tab a Timeline (`active_timeline_diff`, tl-04) whose selected point isn't
  Now and whose last read landed, calls `restore_version`; otherwise an info toast
  `Choose an earlier version on the timeline first.`
- The strip (tl-04's `TimelineStrip`) gets a kiln-ui secondary `Button`
  "Restore This Version" at its right, disabled on Now or while a read is in
  flight, running `timeline.restore`.

## Files

- `crates/fe-workbench/src/local_history_view.rs`
- `crates/fe-workbench/src/file_timeline_view.rs`, `crates/fe-workbench/src/file_timeline_restore_tests.rs` (new)
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/l10n/en-US/commands.ftl`, `crates/fe-workbench/l10n/en-US/navigation.ftl`
- `crates/fe-workbench/src/command_catalog_tests.rs`, `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `docs/user/src/reference/commands.md`

## Precedent

T1277 (5e2ecdeb4): `history.restore_local` and `restore_edits`, whose tests in
`local_history_view_tests.rs` must pass unchanged.

## Reuse

`restore_local_history`'s body (moved, not copied), `restore_edits`, kiln-ui
`Button`. Note for the lead: T2301's "Restore as Edit" (Undo Tree panel) should
call `restore_version` too, or `restore_edits` directly; the panel's spec plans to
share `restore_edits` already.

## Tests (`crates/fe-workbench/src/file_timeline_restore_tests.rs`)

- `restore_makes_the_buffer_the_version`: in a Timeline tab with a save's mark
  selected, `timeline.restore` makes the buffer that save's text, dirty, one undo
  step away from the text before.
- `restore_on_now_is_refused`: on Now, the command shows the info toast and the
  button is disabled.
- `buffer_edited_meanwhile_restores_nothing`: an edit to the buffer between the
  command and the edits landing leaves it as edited, with the existing toast.

`cargo nextest run -p fe-workbench local_history` (the existing restore tests,
unchanged) and `cargo nextest run -p fe-workbench file_timeline` pass.

## Implementation notes

- `Workbench::restore_version` (`local_history_view.rs`) is the old body of
  `restore_local_history`, moved. Its one change: it focuses the right editor
  when the diff is still the active history *or* Timeline tab. `restore_edits`
  is unchanged. T2301's "Restore as Edit" can call it with its diff.
- The button is kiln-ui `Button`; it dispatches `timeline.restore`. A point
  whose read failed can't be restored either: the left side still has another
  point's text.
- `command_catalog_tests.rs` is unchanged: its lists hold what the palette
  offers from the editor or project panel, and `DiffView` commands aren't there.
- The new tests use the crate's shared `opened`, `editor`, `pane`, `run`,
  `draw` and `toasts`. The `Fixture`s in `local_history_view_tests.rs` and
  `file_timeline_view_tests.rs` are private and those files are outside this
  card's scope, so the three lines that install a local history store are now
  in all three (`local_history_view_tests.rs` `fixture`,
  `file_timeline_view_tests.rs` `fixture`, `file_timeline_restore_tests.rs`
  `shown`). A follow-up could move them into `tests/mod.rs`.
