---
task_uid: "01m9cd65cpbv6tg0kgyjpjh51w"
task: "T2421"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests::pull_request_threads passes: a right-side thread on row 12 lays out a header row and its wrapped body rows right after right row 12, a left-side one after its left row; a thread in a folded unchanged run unfolds it; a multi-line thread sits under its last row"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests::pull_request_threads passes: a resolved thread is one row that a click expands and collapses, kept through reload; outdated and file-level threads appear only under the section header and expand; set_wrap_columns(20) wraps a 50-character body into 3 rows; the header's comment count matches"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench commit_diff_tests, commit_diff_view_tests and tests::commit_diff_b3 pass unchanged (a commit diff lays out as before)"
    required: true
    manual: false
---

# Review comments inline in a pull request's diff: each thread under the line it's on, on its side, with author, age and text; resolved threads collapsed; outdated and file-level ones under the file's header; a comment count on each file

# Review comments inline in a pull request's diff: each thread under the line it's on, on its side, resolved threads collapsed, outdated ones listed under the file's header

Part 7 of GitHub pull requests (phase 1, read-only). The pull request's
multi-file diff (card 05) shows its review threads (card 01) where they were
left: rows under the commented line on the left or right side, with the
author, how long ago and the text. This is the "see what reviewers said
while reading the diff" slice; replying and resolving are phase 2.

## What the user sees

- Under a commented row: a thread header row (author bold, `· 2d ago`, a
  `Resolved` badge if so, the reply count) then the comments' text, one row
  per wrapped line, indented to the side it belongs to, in UI sans on a
  neutral soft ground with a 2 px accent bar at its edge (people's work:
  never the agents' Oil spot). Each further comment in the thread under a
  smaller author line.
- A multi-line thread (`start_line..line`) sits under its last row; its
  range's rows get a faint tint.
- A resolved thread is one row, `Resolved · author: first line…`; a click
  expands or collapses it (per thread, kept through reloads).
- Outdated threads (no `line`) and file-level threads: one row under the
  section's header, `2 outdated comments` / `1 comment on this file`,
  expanding to the threads with `was line 41`.
- Each section header shows a comment count (a `Badge`) beside its line
  counts.
- Threads arrive after the diff when the detail read is slower; rows insert
  without moving the viewport's top row.

## What to build

- `commit_diff.rs`: the model takes threads from the `OpenPullRequest`
  (card 05, `pull_request.rs`) for a range source: per section, threads by
  `(side, line)`; new rows `Row::ThreadHeader(section, thread)`,
  `Row::ThreadLine(section, thread, comment, line)`, `Row::Outdated(
  section)` beside `Row::Line` (`commit_diff.rs:384`), laid out in
  `relayout`. Rows under a line that is folded into `Line::Hidden` unfold
  that line's context (a comment is never hidden). `set_wrap_columns(n)`:
  the view gives the side's width in columns; bodies wrap at it (a change
  relayouts). Expanded/collapsed per thread id, kept by `reload` and `show`.
- `commit_diff_view.rs`: draws the new rows (it's a `uniform_list`, so one
  row per wrapped line), clicks on resolved/outdated rows, and the header
  badge. Comment text is plain text in this card (Markdown is a phase-2
  card).
- Updated-ago via `commit_rows::ago` (`commit_rows.rs:27`).
- Strings in `l10n/en-US/github.ftl`.

## Precedent

Multi-file diff rows: b51110d83 / e0d09389d. Rows a host adds under a line
in a review: AI Changes' hunk Comment and Request changes, T1794.

## Reuse

`CommitDiff`'s row model and viewport reads (no second list), `fe_ui::Badge`
(`badge.rs:80`), `commit_rows::ago`, the theme's existing soft grounds
(no new tokens).

## Tests (new files)

`crates/fe-workbench/src/tests/pull_request_threads.rs` (add to
`src/tests/mod.rs`), the model driven with a fixture PR (fe-forge fixture
threads) over the card-05 repo:

- a right-side thread on row 12 lays out header + wrapped body rows right
  after `Row::Line` for right row 12; a left-side one after its left row;
- a thread on a row inside a folded unchanged run unfolds it;
- a multi-line thread sits under its last row;
- resolved threads are one row; a click expands and collapses; the state
  survives `reload`;
- outdated and file-level threads appear only under the header row and
  expand to their threads;
- `set_wrap_columns(20)` re-wraps a 50-character body into 3 rows;
- the header's comment count matches;
- a commit diff (no PR) lays out exactly as before (`commit_diff_tests.rs`,
  `commit_diff_view_tests.rs`, `tests/commit_diff_b3.rs` unchanged).

## Implementation notes

- **Model** (`commit_diff.rs`): `CommitDiff::set_threads` (a range's only;
  `OpenPullRequest::land_pull` calls it with the pull request's threads).
  New rows `Row::Outdated`, `Row::ThreadHeader`, `Row::ThreadLine` and one
  more, `Row::ThreadAuthor(section, thread, comment)`, for a further
  comment's smaller author line. Threads match a section by
  `workdir.join(thread.path)`. A thread whose row is in a fold splits the
  fold (`unfolded`): the row and `CONTEXT_ROWS` around it show, the rest
  stays folded; applied as texts land and, when threads land later, to the
  read sections' `Diffed` (now `Clone`, via `Arc::make_mut`). An outdated
  thread is listed under `Row::Outdated` even when GitHub still gives it a
  `line` (r1 F1): it isn't placed, doesn't unfold or tint. So is a thread
  on a line the diff hasn't, or on a section that's binary or failed, so
  no comment is ever hidden. `wrap` keeps a comment's spaces as written
  (indented code keeps its shape), breaks only at a run of spaces, which
  the break drops, and makes a tab four spaces (r1 F4). Expanded state is kept by thread id and by
  section path, untouched by `load`/`show`/`set_threads`.
- **View** (`commit_diff_view.rs`): `ViewRow::Outdated` and
  `ViewRow::Thread { section, side }` (the model row via `model_rows`). In
  a hunk, a pair's left row's threads come first, then its right row's.
  Comments wrap at the columns of the UI font's `W` that fit a side's
  card, past the widest gutter of the sections with threads, its bar and
  padding, with no minimum (r1 F3). Folds shown by hand are kept by
  their left rows, not their line index, so a thread splitting a fold
  before one doesn't collapse it again, and a fold row is matched by
  where it starts (`ViewRow::same_place`) when the view keeps its top row:
  when the model's `threads_changed` count moves, it shifts the list's
  scroll offset by whole rows (`keep_top`) (r1 F2).
  Ground: `background.blend(state.hover)`; bar: `accent.base`; spanned
  rows: `accent.subtle` at half alpha (no new tokens).
- **Reused:** `fe_ui::Badge` (neutral, named for screen readers) for the
  header count; `commit_rows::ago`/`now`; tests use `tests::git`, `draw`.
- **Not reused, for a follow-up:** the `Resolved` marker is drawn as
  success-coloured text, not a filled label, because the label badge the
  Pull Requests panel uses (`badge`, `pull_requests_panel.rs:243`) is
  private there and out of scope. It belongs in kiln-ui (a text label
  badge beside `Badge`) so both can share it.
- **Out-of-scope edit:** `commit_diff_tests.rs:103` gained one match arm
  in its `layout` helper, which matches `Row` exhaustively; the spec's new
  `Row` variants don't compile without it. No assertion changed (C3).
- The tests build their own range repo on `tests::committed_repo` (a
  40-line file, two hunks, folds) rather than card 05's (two-line files,
  no fold to unfold), and make the threads as fe-forge's model gives
  them. A test beyond the
  criteria checks threads landing after the diff keep the top row.
