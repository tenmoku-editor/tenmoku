---
task_uid: "01m9eq2404tjf54zpzz9d4m4mg"
task: "T890"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test show_opens_a_timeline_tab passes: one diff view tab, right side the file's buffer, a mark per point plus Now; running it again shows the same tab"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test scrubbing_shows_the_file_then passes: a save's mark shows that save's text on the left titled with its label; an undo mark shows the text at that change; Now gives an empty diff"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test latest_read_wins passes: three marks selected in one frame land only the third's text"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests untitled_buffer_answers_e32 and no_history_shows_the_empty_line pass"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench passes, command catalogue and typed command id tests included; docs/user/src/reference/commands.md lists timeline.show"
    required: true
    manual: false
---

# File: Show Timeline opens a tab that scrubs through the file's commits, saves and edits: drag along the strip and the file at that moment shows read-only, diffed against now (Mac T2433)

# File: Show Timeline: a tab that scrubs through a file's commits, saves and edits, diffed against now

Part 4 of the file timeline (design-timeline.md), the one the user sees.
`timeline.show` ("File: Show Timeline", palette, no default key) opens a
Timeline tab for the active file: a diff view whose right side is the live buffer
and whose left side, read-only, is the file at the point chosen on a scrubber
strip across the top. Marks for git commits, local history entries and undo
states, oldest left, **Now** right; drag, click or arrow keys move through them
and the left side and the diff follow, reads latest-wins. Restoring is tl-05.

## What to build

`crates/fe-workbench/src/file_timeline_view.rs` (new), declared from
`workbench_commands.rs` as `local_history_view` is:

- **Command** `timeline.show` (`#[command(id = "timeline.show")]` in
  `workbench_commands.rs`), title in `commands.ftl`. For the active text editor's
  file: an untitled buffer answers `E32: No file name` as `diff.compare_saved`
  does; a Timeline tab already open for the path is shown instead.
- **Opening**: `read_timeline` (tl-03); the tab opens at once with the left side
  empty and titled `Loading history…`, then the newest point before Now is
  selected when the list lands. It's a `DiffView` made through the
  `Workbench::new_diff` / `place_diff` / `show_diff` path `finish_saved_diff`
  (`git_diff.rs:1668`) uses, the left a read-only `EditorModel` over a new
  buffer, the right the file's model (`file_model`, or the file read from disk
  as `finish_saved_diff` does). Its `Compared` entry (`git_diff.rs:155`) gets a
  `timeline: bool` field so it's found as one (`active_timeline_diff`, beside
  `active_history_diff`).
- **Strip**: `TimelineStrip`, a GPUI view set as the diff view's toolbar
  (`DiffView::set_toolbar`, tl-02), rendering the kiln-ui `Scrubber` (tl-01) with
  one mark per point plus Now; styles: commit (`Icon::GitCommitVertical`,
  `vcs.modified`, full height), history save or disk change (`Icon::Save`,
  `text.secondary`, 2/3 height), undo state (no icon, `text.muted`, 1/3 height);
  a point with two sources takes the first's style. Mark labels and day groups
  from tl-03's `label` and `day`. The strip's accessible name is "File timeline".
- **Scrubbing**: `on_change` sets the selected point, bumps a generation, sets the
  left title to the point's label (`DiffView::set_title`, tl-02), and, if no read
  is in flight, starts `text_of` (tl-03). When a read lands for an older
  generation it is dropped and the newest wanted point is read; when it lands for
  the current one the left buffer's text becomes it as one edit of only the
  changed span (`git_diff::changed_span`, `git_diff.rs:524`), so the diff view
  re-diffs as it does on any edit. A `Failed` read keeps the previous text and
  puts the message in the left title. Selecting Now makes the left side the
  buffer's current text (an empty diff).
- **Empty**: with no points, the strip shows only Now and the line `No earlier
  versions of this file: saves, edits and commits will appear here.`
- The list is a snapshot of when the tab opened; running `timeline.show` again on
  an open tab reads it again (as the History panel does).

## Files

- `crates/fe-workbench/src/file_timeline_view.rs` (new), `crates/fe-workbench/src/file_timeline_view_tests.rs` (new)
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/git_diff.rs` (`Compared::timeline`, `active_timeline_diff`)
- `crates/fe-workbench/l10n/en-US/commands.ftl`, `crates/fe-workbench/l10n/en-US/navigation.ftl`
- `crates/fe-workbench/src/command_catalog_tests.rs`, `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `docs/user/src/reference/commands.md`

## Precedent

T1277 (5e2ecdeb4): a palette command opening a version of the file read-only
against its buffer through `git_diff.rs`'s diff paths, with `Compared::history`.
T735 (ba92dd0f9): the files a new palette command touches (`commands.ftl`,
`command_catalog_tests.rs`, `typed_command_ids_tests.rs`, `commands.md`).

## Reuse

`DiffView` (whole: navigation, inline, folding, Syntax mode); `new_diff`,
`place_diff`, `show_diff`, `may_show`, `file_model` in `git_diff.rs`;
`changed_span`; kiln-ui `Scrubber`; tl-03's model, labels and readers. No second
diff renderer, no second list of versions.

## Tests (`crates/fe-workbench/src/file_timeline_view_tests.rs`)

A workbench with a temp local history store, no repo (git points are tl-03's
pure tests), a file opened, saved twice and edited:

- `show_opens_a_timeline_tab`: `timeline.show` opens one diff view tab whose
  right side is the file's buffer and whose strip has a mark per point plus Now;
  running it again shows the same tab.
- `scrubbing_shows_the_file_then`: selecting the first save's mark makes the left
  side that save's text and its title the save's label; selecting an undo mark
  shows the text at that change; Now gives an empty diff.
- `latest_read_wins`: selecting three marks in one frame lands only the third's
  text (the first two reads dropped).
- `untitled_buffer_answers_e32`: an untitled buffer gets the `E32` message and no
  tab.
- `no_history_shows_the_empty_line`: a never-saved, unedited file shows only Now
  and the empty-state line.

`cargo nextest run -p fe-workbench file_timeline` passes; the command catalogue
and typed command id tests pass with the new id.

## Implementation notes

- Reused: kiln-ui `Scrubber`/`ScrubberMark`/`ScrubberStyle` (T2430) for the
  strip; `DiffView::set_toolbar`/`set_title` (T885); tl-03's `read_timeline`,
  `text_of`, `label`, `day` (`file_timeline.rs`); `new_diff`, `place_diff`,
  `show_diff`, `landing`, `may_show`, `file_model` and `changed_span` in
  `git_diff.rs` (the last widened to `pub(crate)`); `tests::toasts` and the
  `find_bar` test helpers.
- `git_diff.rs` gains `Compared::timeline`, `active_timeline_diff`,
  `open_timeline_diff`, `new_timeline_diff` and `show_timeline_diff`.
  `new_timeline_diff` takes the file's live model (`file_model`), else reads
  the working file from disk off the main thread with `read_file` (as
  `compare_revision` does) and makes a path-bearing model of it; it never
  splits another diff's side, so a Timeline opened from a staged diff
  compares the working file, not the index (review F1;
  `a_staged_diff_opens_the_working_file`). Its `setup` callback builds the
  strip once the tab exists, the read being asynchronous.
- Now follows the buffer (review F2; `now_follows_the_buffer`): while Now
  is shown, the strip re-copies the buffer's text when its version moves,
  heard from the diff view's notifications and, for edits made in another
  editor of the buffer (which the diff view only catches as it draws, where
  a notify reaches no observer), by looking every 250 ms, as `DiffView`'s
  own `POLL` does. Choosing another mark stops it.
- The tab title keeps the left side's name `Timeline`
  (`a.txt (Timeline ↔ Working Tree)`); the header shows `Loading history…`,
  then each point's label, via `set_title`.
- Mark colours: kiln's text tokens are `primary`, `muted` ("secondary
  text") and `faint`; there is no `text.secondary`. Saves and disk changes
  take `text.muted`, undo states the step below, `text.faint`, keeping the
  spec's three ranks. Now's mark is `text.primary`, full height.
- Reads: one in flight at a time; a read landing for an older generation
  is dropped and the selected point read. Commit text is normalised with
  `Buffer::from_file_contents` before it lands, as `fixed_side` does.
- `timeline.show` is added to `command_catalog_tests.rs`'s
  `LISTED_IN_THE_EDITOR` and `typed_command_ids_tests.rs`'s `MOVED` (its
  title and `editor` context), as T735 added its command.
- Follow-up: `file_timeline.rs`'s `#![cfg_attr(not(test), allow(dead_code))]`
  ("until tl-04 reads these") is now stale; the file is outside this card's
  scope.
