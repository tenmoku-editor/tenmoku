# TODOs

A panel of the workspace's `TODO`, `FIXME`, `HACK` and other keyword comments.
Open it from its button in the sidebar's rail.

The first time the panel is shown, a background job reads the files of every
open, trusted folder. It is in Runs, where it can be cancelled, as from the
panel's **Cancel**. The panel then lists what it found in a tree, a row for
each file. Expand a file to see its items, and double-click one, or press
Enter on it, to open its line. **Refresh** scans again.

A saved file is looked in again by itself: at once while the panel is shown,
and when it is next shown otherwise. A scan cancelled or failed isn't started
again by showing the panel: **Refresh**, the next save or a change of settings
does.

## Capabilities

- `panels`, for the panel;
- `jobs`, for the scan;
- `fs.read:workspace`, to read the files, and to open one.

It writes nothing, runs no programs and makes no network requests.

## Settings

In `settings.toml`, or a trusted project's own settings:

```toml
[plugins."tenmoku.todos"]
keywords = ["TODO", "FIXME"]
exclude = [".git", "target", "docs/**/*.md"]
```

- `keywords`: the words listed, the ones the editor's own badges know by
  default. One counts where it is a whole word, in the case written, followed
  by `:` or by a name as in `TODO(ana):`.
- `exclude`: globs of the files and folders left out. One with no `/` matches a
  name at any depth; one with a `/` matches a path from the project's folder.
  `*` and `?` match within a name, and `**` any number of folders.

Changing either scans again.

## Limits

- Files over 2 MiB, files that aren't text, and links are left out.
- A file is read in the encoding the editor would detect, with its line endings,
  so an item opens at its place.
- It lists at most 1,000 items of a file and 10,000 in all, and shows at most
  3,000 rows at once.
- It doesn't know a language's comments: a keyword in a string counts too. Nor
  does it read `.gitignore`: what to leave out is `exclude`.

## Building

```zsh
rustup target add wasm32-wasip2   # once
./build.zsh                       # arguments go to cargo, such as --offline
cargo test                        # what needs no host, natively
```

`build.zsh` builds the crate for `wasm32-wasip2` and copies the component to
`todos.wasm`, which `extension.toml` names and the repository keeps, since CI
doesn't build guests. `crates/fe-workbench/tests/first_party_todos.rs` loads it
in the editor's plugin host. Rebuild it after any change here, to the WIT or to
the host's world.

It isn't listed in the signed index yet (no `registry.toml`): the registry's
archives hold no settings schema, which `extension.toml` names.

## Licence

Apache-2.0, like Tenmoku. No third-party assets.
