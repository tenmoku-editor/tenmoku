# The workbench's HostSet, phase 1a-wb (T442): choices and limits

The decision is `docs/decisions/j8wvgszah0-remote-development.md` (D). The
scope was widened by respec (rev 2) with items 1–5 of
`docs/decisions/x11wf7kwqg-workbench-host-set-scope.md`. Items 6–8 (opening
a file into a tab, saving through `SaveJob`, `pane.rs`, fe-editor `disk.rs`,
fe-gpui `pane_item.rs`) belong to the follow-up card.

## HostSet and the window's choice

- **`HostSet` has `fs`, `watch` and `search`** (fe-host `lib.rs`), one
  `Arc<dyn …>` per trait, as D § 5 has it. `HostSet::local()` is gone:
  fe-host can't build `LocalWatch` or `LocalSearch` (they're fe-project's),
  and its `LocalFs` has no tree operations, so a set built from it was
  never a window's. fe-project's `local_hosts()` now holds `LocalTreeFs`,
  `LocalWatch` and `LocalSearch`. `RemoteHost::host_set()` holds the
  `RemoteHost` for all three.
- **`ProjectLocation::hosts(local)`** takes the local set's maker, since
  fe-host can't call fe-project. fe-workbench's `hosts_for(location)` passes
  its own `local_hosts`. `fastedit`'s CLI asks `hosts_for` whether a remote
  target can be opened (it still can't).
- **The workbench's local hosts** (`fe_workbench::local_hosts`) are
  fe-project's, with `fs` wrapped in `LocalProjectFs` (`search_replace.rs`),
  which forwards every call and adds the project replace's operations
  (below).
- **The Workbench holds `location: Option<ProjectLocation>` and `hosts`.**
  `Workbench::new` uses the local hosts. `Workbench::with_hosts(launch,
  hosts, …)` is what a remote window (phase 5) and the tests use. A re-root
  (`set_root`, `close_root`) moves `location` to the new root and keeps
  `hosts`: a local root stays on the same machine, and `set_root` takes a
  local path.
- **Entities get the hosts when they're made.** `ProjectPanel::with_hosts`
  (`new` is the local one, for its existing callers), `SearchPanel::new(root,
  hosts, …)` (its only caller is the workbench), and `QuickOpen::set_host`
  (the palette's constructor is in `workbench_palettes.rs`, out of scope;
  the walk starts only once the palette opens, so the host is set first).
  The pickers that build a `QuickOpen` of their own (`git_diff.rs`,
  `chat_context.rs`) are out of scope and keep the local `LocalSearch`.

## Sites

| Site | Through the host | Still local, and why |
|---|---|---|
| Project tree (`project_panel.rs`) | Listings: `Listing::run_on(fs)` (`list_tree`). Watching: `watch.watch(root)`, its subscription forwarded to the panel's async channel by a thread (`forward`), its source held where the `ProjectWatcher` was | `FileTree::open` (opening and first listing of the root) and `FileTree::apply` are fe-project's own I/O (5zajsn5anw "Not here"). The folder-marker probe (`MarkerProbe::run`) has no host call |
| Tree operations (`project_panel_ops.rs`, `_clipboard.rs`) | create, rename, duplicate, copy, paste name, move, trash, exists, and `canonicalize` for a moved path's folders | `entry_identity` (lstat identity; on Windows kiln's) and `symlink_metadata` for an entry's kind: `FsHost` has neither call (5zajsn5anw left `entry_identity` off the trait) |
| Tree undo (`project_panel_undo.rs`) | trash, restore, in_trash; whether to record is the host's `restores_from_trash` | The undo commands are registered by this machine's `fs_ops::restores_from_trash`: the registry is global, not per window |
| `path_commands.rs`, `project_panel_os.rs` | — | No file I/O: `relative_path` is path arithmetic, and Reveal is the OS's |
| Workspace edits (`workspace_edit.rs`) | Root `canonicalize`, `truncate`, trash, create, rename; closed files read with `loader::read_on(fs)` | `symlink_metadata` checks and kiln's `path_identity` (as above); a closed file's write is `EditorModel::save`, a `SaveJob` (follow-up card) |
| Disk sync (`disk_sync.rs`) | `stat`, `read` (decoded with `Buffer::read_bytes`), and the paths' `canonicalize` | `canonicalize(path)`, the local form, stays for `debug_breakpoints.rs` (out of scope) |
| Encoding picker | Reopen in an encoding: `loader::read_with_on(fs)` | Save with encoding is a `SaveJob` |
| Loader | `read_on` / `read_with_on` take a host; `read` / `read_with` are the local ones | `open` and tabs (follow-up card); `.editorconfig` lookup is fe-config's |
| Auto save | — | It does no I/O of its own: it runs the editor's save (`SaveJob`, follow-up card) |
| Quick Open | `search.files(root)`, batches into the `FinderIndex` | `FinderIndex::new` and `apply` (fe-project's own) |
| Find in Files, `:vimgrep`, TODOs | `search.search(root, …)`, drained by `search_panel::drain`; a match's line read again (offsets, columns, a cut TODO) through `fs.open_read` | — |
| Project replace | `beneath`, `check_beneath`, `read_beneath`, `write_beneath` (below) | — |
| Project settings file (D § 10) | — | kiln's config service reads and watches it (`watch_root_settings`); kiln can't depend on fe-host |

## Search through `SearchHost`

- Each caller starts the stream where it made its cancel flag before, on
  the main thread (`host.search` only compiles the globs and starts a
  thread, as `PathFilter::new` already did there). A run keeps its own flag
  beside the stream's (`search_panel::RunCancel`): cancelling sets both, so
  the producer stops as before, and only the run's says it was cancelled.
  The stream's alone can't, as dropping a stream read to its end sets it
  too, which made every finished `:grep` look cancelled at first.
  `SearchPanel::cancel_flag` still hands out the run's flag.
- The filter goes as globs (`SearchFilter::globs`). The panel and `:vimgrep`
  still compile a `PathFilter` first, so a bad glob is reported before the
  search as before. A host that refuses one at the end gets the same
  message.
- `SearchFailed::Io` (the host couldn't run it: a thread that won't start
  here, a lost link later) is new. The panel shows its error text
  (`Status::Unavailable`), and `:vimgrep` says it as an error. The TODO
  picker lists nothing, as for any failed search.

## Matching lines read again (review round 1, F1)

The search panel decodes offsets, `:vimgrep` counts columns, and the TODO
picker reads a long line again, each from the matched file. Before there
was a host, each opened that file its own way: the panel without
following a symlink (`open_regular`), `:vimgrep` beneath the root as the
search did (`open_match`), and the TODO picker with plain `File::open`.
Each then read parts of it through one handle. `FsHost::open_read(path,
how)` hands back a `ReadAt` (reads at offsets of the one file opened).
`OpenRead::{NoFollow, Beneath(root), Follow}` names the three ways, so
each caller asks for its own and nothing changes locally. Its local impl,
in `LocalProjectFs`, is those three openings, unchanged. A host without
one fails with `Unsupported`, and each caller falls back as it does when
the file can't be opened: the panel keeps the search's offsets, `:vimgrep`
counts in the preview, and the TODO picker skips a cut line.
`search_panel::publish` and `decode_batch` keep their signatures for their
tests (`publish_on` and `decode_batch_on` take the host).

## Quick Open's list (review round 1, F2 and F3)

- **Cancelling** (`WalkCancel`): the picker's flag ties itself to the file
  list stream's flag as soon as there is one (`attach`), and sets that one
  whenever it's cancelled, before or after. A host waiting for the cancel
  without sending a batch therefore stops while the walk waits on it.
  Before, the walk checked its flag only between batches.
- **How it ended**: `walk_files` reads the stream's end. Only `Ok(complete:
  true)` is a built index. An error, no end value, or `complete: false`
  drops the index, logs why, and leaves the build `NotStarted`, so the next
  opening walks again. On this machine the list ends incomplete only when
  cancelled, as the workbench goes.

## Project replace through the host

Its closed files are read and written beneath the folder searched,
following no symlink, with the folder's identity checked before the rename
(the module doc's "Within the project"). `FsHost::read` and `write_atomic`
can't carry that: they follow symlinks and have no folder re-check, so a
swap the tests pin (`swapped_files_are_skipped`,
`a_folder_swapped_during_the_write_is_refused`, …) would be written
through. They also skip the module's test hooks. So `FsHost` gains four
calls, defaulting to `Unsupported` as the tree operations do: `beneath(root)`,
`check_beneath`, `read_beneath` and `write_beneath(…, bytes, read_stamp)`,
with the plain `Beneath` (root, resolved, id) and a `BeneathRefused` reason
that the workbench words with its existing keys. Their local impl is
`search_replace.rs`'s code, unchanged but for returning reasons instead of
words. It stays in that module because its tests hook into it, and
`LocalProjectFs` serves it. `Boundary` now holds the `Beneath` and its host,
so `replace(boundary, …)` keeps its signature. The one behaviour difference
is that a closed file's new text is encoded into memory before the write
(the write takes bytes, as `write_atomic` does). `prepare_closed` has
already checked that it encodes.

A remote host has none of the four yet, so a remote window's replace
leaves each closed file with "unsupported". The server card can implement
them, or a generic default over `read` and `write_atomic(Matches)` can be
added.

## Carried T386 F8 (project_panel.rs:1464)

Not fixed here. Reusing listed folders' markers instead of probing them
needs `MarkerCache` to know a folder's unfiltered listing
(`fe-project/src/folder_markers.rs`, out of scope). It would also change the
panel's I/O, and this card changes no behaviour.

## Tests

`crates/fe-workbench/src/tests/host_set.rs`: a `Recording` host over the
workbench's local hosts records every call, and can serve a file's bytes
and stamp in place of the disk.
- C1: the location and `hosts_for`; a new root keeps the hosts; a folder
  listing goes through `list_tree`.
- C2: create, rename, trash, undo of a trash (`in_trash`, `restore`) and of
  a create (`trash_recorded`); Quick Open (`files`); Find in Files
  (`search`); project replace (`beneath`, `check_beneath`, `read_beneath`,
  `write_beneath`).
- C3: DiskSync reloads a clean buffer from what the host says, with the
  disk here unchanged; over unsaved changes it asks, and Keep Mine takes the
  host's stamp.
- The watch's forwarding, which the panel doesn't start in tests, runs on
  its own (`a_watch_is_forwarded_until_its_source_goes`).
- Round 1: the host serves a file other than the disk's, and the panel's
  offsets, `:vimgrep`'s columns and a long TODO's text come from it. Quick
  Open walks again after a list the host failed, at once or after a
  batch. A walk cancelled while its list waits, or before the list begins,
  stops it (std threads; the waiting host sends nothing until cancelled).

The auto save skip toast comes from a `SaveJob`'s `ChangedOnDisk` and isn't
driven by the host until the follow-up card. Its existing tests are
unchanged.
