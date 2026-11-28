# Workbench HostSet (T442): the scope can't hold C1 and C2

The decision is `docs/decisions/j8wvgszah0-remote-development.md` (D). The
card scopes the fe-workbench site files, but the things they would go
through live outside it. Blocked before any code change; this is the
proposal.

## What's outside the scope, and why each is needed

1. **`crates/fe-workbench/src/workbench.rs`**: the `Workbench` struct (and
   `set_root` / `close_folder`) is here, not in `lib.rs` or
   `workbench_root.rs`. C1's "a Workbench holds its ProjectLocation and a
   HostSet" is two fields on it, and C2's "a workbench given a recording
   host" is a constructor or setter on it.
2. **`crates/fe-host/src/lib.rs`**: `HostSet` has only `fs`. D § 5 has one
   `Arc<dyn …>` per trait, and `docs/decisions/7p724bm90r-watch-search-host.md`
   says this card adds `watch` and `search`. `HostSet::local()` can't
   build them (`LocalWatch` and `LocalSearch` are fe-project's), so it goes,
   or takes them.
3. **`crates/fe-host/src/location.rs`** (and `location_tests.rs`,
   `crates/fastedit/src/cli.rs`, which calls `location.hosts().err()`):
   `ProjectLocation::hosts()` returns `HostSet::local()`, which is also
   wrong for a window today, since `LocalFs` has none of the tree's
   operations. Proposed: `hosts(&self, local: impl FnOnce() -> HostSet)`.
4. **`crates/fe-project/src/fs_ops/host.rs`**: `local_hosts()` gains
   `LocalWatch` and `LocalSearch` (the 7p724bm90r note names this file).
5. **`crates/fe-remote-client/src/remote/mod.rs`**: `RemoteHost::host_set()`
   is a `HostSet` literal; it gains its own watch and search.
6. **Open: `crates/fe-workbench/src/pane.rs`**. Tabs load through
   `loader::open` / `loader::read` at `pane.rs:892`, `:1022` and `:1402`,
   so the pane needs the window's `FsHost` handed in for C2's "open".
7. **Save: `crates/fe-editor/src/disk.rs` and `crates/fe-gpui/src/pane_item.rs`**
   (maybe `view.rs` for the field). Every save, manual or auto, runs
   `SaveJob::run()` in fe-gpui's `run` (`pane_item.rs:1763`), which calls
   `LocalFs::commit` directly. For the host to see the save with its
   `WriteExpect`, `SaveJob` needs a `run_on(&dyn FsHost)` and the editor
   view an `Arc<dyn FsHost>` the workbench sets when it makes the editor.
   `Saved::is_current` stats locally too. `hot_exit.rs` runs `job.run()`
   at three sites (319, 480, 546) and would follow.
8. **An `FsHost` save method** (`fe-host/src/lib.rs`, and its
   `LocalTreeFs` override in `fs_ops/host.rs`). `write_atomic` takes bytes
   and has no `CommitOptions`, but a local save streams the snapshot and
   sets `deleted_is_written` (and `at_the_path` for Save As)
   (docs/decisions/h6ngbbm2jd-fe-host.md). Routing saves through
   `write_atomic` would change behaviour: a file deleted since it was read
   would become a conflict, and every save would be encoded into memory first.
   Proposed: `FsHost::save(path, expect, write: &dyn Fn(&mut dyn Write) ->
   io::Result<()>, flags)`, which by default buffers and calls
   `write_atomic`, with `LocalFs`/`LocalTreeFs` overriding it with
   `commit` and the options. That keeps local saves exactly as they are.

## Left out either way

- The project settings file (D § 10) is watched by the kiln config
  service (`workbench.rs` `root_settings: kiln::platform::config::FileWatch`),
  and kiln can't depend on fe-host. It stays local for a later card.
- `agent_tools.rs`, `chat_tool_loop.rs` and `lsp.rs`, as the card says.

## Suggested split

- **1a-wb-i** (the card as scoped, plus items 1–5): the workbench holds the
  location and `HostSet` with watch and search, and the tree, tree undo,
  watcher, Quick Open, Find in Files, project replace, disk sync and the
  encoding picker go through it. C2 then covers tree create, rename, trash
  and undo, Quick Open and Find in Files.
- **1a-wb-ii** (items 6–8): open and save through the host. C2's open, save
  and auto save cases, and C3's prompts driven by a host `Conflict`, go
  here.
