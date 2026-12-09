---
task_uid: "01m9ce2tbk40n21x9xa1fppnzz"
task: "T882"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test points_are_ordered_by_time_oldest_first passes"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test save_in_both_sources_is_one_point passes: a Saved entry 800 ms after an undo node with a save is one point; 5 s after is two; an External entry is never merged"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test caps_keep_the_newest passes: 1,200 undo nodes keep the newest 1000 and the current state is left out"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests labels_say_what_each_point_is and text_of_reads_each_source pass"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench passes; relative times come from commit_rows::ago (no new how-long-ago function)"
    required: true
    manual: false
---

# File timeline model: a file's git commits, local history entries and undo states as one time-ordered list, saves found in both merged, with the text at any point (Mac T2432)

# File timeline model: a file's commits, local history and undo states as one ordered list of points

Part 3 of the file timeline (design-timeline.md). The headless core: gather the
three sources of a file's past (the git commits that touched it, its local
history entries, the undo states of the user's edits), order them by time into
one list ending at **Now**, fold a save that appears in both local history and
the undo tree into one point, cap each source, and give the text at any point.
Nothing shows it yet; tl-04 draws it.

## What to build

`crates/fe-workbench/src/file_timeline.rs` (new; GPUI only at its edges, the
merge pure):

```rust
pub(crate) enum Source {
    Commit { commit: Arc<CommitInfo>, path: PathBuf },     // fe_git::FileCommit
    History { id: EntryId, reason: Reason, len: u64 },     // fe_buffer::local_history::Entry
    Undo { seq: u64, inserted: usize, removed: usize, saved: bool },
}
pub(crate) struct Point { pub at_unix_ms: u64, pub sources: Vec<Source> }  // 1 or 2 sources
pub(crate) struct Timeline { pub points: Vec<Point> }  // oldest first; Now is implicit, after the last

pub(crate) fn merge(commits: Vec<FileCommit>, entries: Vec<Entry>, tree: &UndoTree) -> Timeline;
pub(crate) enum TextOf { Ready(String), Failed(String) }
```

- **merge**: commits at their commit time, entries at `Entry::time`, undo nodes
  at `UndoNode::at_unix_ms`; sort by time, ties ordered commit, history, undo. A
  `History` entry with `Reason::Saved` within 2,000 ms of an undo node whose
  `saves` is non-empty becomes one point with both sources. Caps: at most
  `git_history::LIMIT` (1000) commits (the caller asks `file_log` for that many),
  every entry, and the newest 1000 undo nodes. An undo node equal to the tree's
  `current` state is left out (it is Now).
- **Reading** (methods on `Workbench`, in this file):
  - `read_timeline(path, buffer, cx) -> Task<Timeline>`: `Repo::file_log(path,
    LIMIT)` and `LocalHistory::entries(path)` on the background executor (the repo
    and store found as `git_history.rs` and `local_history_view.rs` find them; no
    repo or no store is just no points of that kind), `Buffer::undo_tree(&Origin::User)`
    read on the main thread first.
  - `text_of(point, path, buffer, cx) -> Task<TextOf>`: local history first when a
    point has it (`LocalHistory::read`, decoded as the local history browser
    decodes it), else a commit's `Repo::text_at(id, &commit_path)` on the background
    executor (`None` reads as an empty text: the file didn't exist), else
    `Buffer::text_at(&Origin::User, seq)` on the main thread (`Err(UndoError)` is
    `Failed` with its message).
- Labels for tl-04, built here so they are tested: `label(point, now)`:
  `a1b2c3d Fix the parser · Daryl · 3 days ago`, `Saved · 2026-12-08 14:05 ·
  12 KB`, `Changed on disk · …`, `Change 42 · 2 minutes ago · +12 −3`, and a
  day group `day(point)` (`Today`, `Yesterday`, `2026-12-01`). Relative times from
  `commit_rows::ago` (`crates/fe-workbench/src/commit_rows.rs:27`), stamps from
  `local_history_view::stamp`, sizes from `fe_gpui::size_text`. New strings in
  `crates/fe-workbench/l10n/en-US/navigation.ftl`.

## Files

- `crates/fe-workbench/src/file_timeline.rs` (new), `crates/fe-workbench/src/file_timeline_tests.rs` (new)
- `crates/fe-workbench/src/workbench_commands.rs` (`#[path]` mod lines, as `local_history_view` is declared there)
- `crates/fe-workbench/src/commit_rows.rs` and `crates/fe-workbench/src/git_commands.rs` (`ago`/`now` to `pub(crate)`, the `commit_rows` module to `pub(crate) mod`: visibility only)
- `crates/fe-workbench/src/local_history_view.rs` (`stamp` visibility only)
- `crates/fe-workbench/l10n/en-US/navigation.ftl`

## Precedent

T1277 (5e2ecdeb4): reading a file's local history entries and an entry's text off
the main thread in `local_history_view.rs`. T590 (fd6710011): `file_log` and a
commit's text in `git_history.rs`. T2387 (d30474d4f): `undo_tree`, `text_at`.

## Reuse

`Repo::file_log`, `Repo::text_at`, `LocalHistory::entries`/`read`,
`Buffer::undo_tree`/`text_at`, `commit_rows::ago`, `local_history_view::stamp`,
`fe_gpui::size_text`. Don't add another "how long ago": there are already five
(`commit_rows.rs:27`, `git_blame.rs:828`, `git_branch.rs:827`,
`local_history_view.rs:66`, `notification_inbox_view.rs:939`); record them in
Implementation notes for a follow-up that folds them into one.

## Tests (`crates/fe-workbench/src/file_timeline_tests.rs`)

Pure `merge` tests with hand-built `FileCommit`s, `Entry`s and `UndoTree`s:

- `points_are_ordered_by_time_oldest_first`: two commits, two entries, three undo
  nodes interleaved in time come out in time order, ties commit, history, undo.
- `save_in_both_sources_is_one_point`: a `Saved` entry 800 ms after an undo node
  with a save is one point with both sources; one 5 s after is two points; an
  `External` entry is never merged.
- `caps_keep_the_newest`: 1,200 undo nodes keep the newest 1000; the current
  state's node is left out.
- `labels_say_what_each_point_is`: a commit, a save, a change found on disk and an
  undo node give the labels above at a fixed `now`.

One GPUI test, a buffer with edits and a temp local history store, no repo:
`text_of_reads_each_source`: an undo point's text is the buffer's text at that
change; a local history point's is the entry's.

`cargo nextest run -p fe-workbench file_timeline` passes.

## Implementation notes

- `crates/fe-workbench/src/file_timeline.rs`, declared from
  `workbench_commands.rs` beside `local_history_view`: `merge`, `label`,
  `day`, and `Workbench::read_timeline` / `Workbench::text_of`. Nothing calls
  them outside tests until tl-04, so the module allows dead code outside
  `cfg(test)`.
- `read_timeline` and `text_of` take the editor (`&Entity<EditorView>`), not a
  buffer: `EditorModel` doesn't expose its shared `Rc<RefCell<Buffer>>`, and a
  `&Buffer` borrowed from the editor can't be held across `&mut Context`.
- Merge details the spec left open: a merged save's point is at the entry's
  time; each undo node and each `Saved` entry is matched at most once, the
  nearest node within 2,000 ms (either side) first; the current state is left
  out before the 1,000 cap, so 1,000 undo points remain; at the same time,
  each source's points stay oldest first. `label` of a merged point is its
  entry's (`Saved · …`). `day` takes `now` as `label` does.
- Labels: `fe_gpui::size_text` says `KiB` and `bytes` (`12 KiB`), not `KB`.
  `text_of` decodes a local history entry as `open_history_entry` does
  (`Buffer::from_file_contents` on lossy UTF-8, so rows end at `\n`); a
  commit's text is `Repo::text_at`'s as is.
- Reused: `Repo::file_log`, `Repo::text_at`, `LocalHistory::entries`/`read`,
  `Buffer::undo_tree`/`text_at`, `commit_rows::ago`/`now` (now `pub(crate)`,
  the module `pub(crate) mod`), `local_history_view::stamp` (already visible to
  a sibling of `local_history_view`, so unchanged), `fe_gpui::size_text`,
  `git_history::LIMIT`, `git_commands::git_untrusted`, `Workbench::git_trust`.
- Copy for a follow-up: `file_timeline::find_repo` repeats the repository
  lookup at the top of `git_history::read_log`
  (`crates/fe-workbench/src/git_history.rs:149`), which is private and outside
  this card's scope; `read_log` could return to calling a shared
  `find_repo`.
- The how-long-ago functions to fold into one (follow-up):
  `crates/fe-workbench/src/commit_rows.rs:27` (`ago`, used here),
  `crates/fe-workbench/src/git_blame.rs:827` (`ago`),
  `crates/fe-workbench/src/git_branch.rs:827` (`ago`),
  `crates/fe-workbench/src/local_history_view.rs:104` (`when`, with the
  `workbench-navigation-local-history-row` message), and
  `crates/fe-workbench/src/notification_inbox_view.rs:939` (`age`).
