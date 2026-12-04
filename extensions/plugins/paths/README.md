# Paths

Reads the relative paths written in string literals, such as `"./src/…"`:

- **Completion.** Inside a literal, once the path has a separator, the files
  and folders of the folder written so far are offered, after the language
  servers' items. The selected item shows the file's size, or how many entries
  the folder has.
- **Go to Definition** on a literal that names a file opens it.
- **Inlay hints.** A literal naming a file shows the file's size, and the hint
  tells the exact number of bytes.

A path is read from the folder of the file it is written in. It is looked up
only inside the folders open in the editor: one that leads outside them, by
`..` or by a link, names nothing.

`/` separates the parts of a path, and so does an escaped backslash (`\\`). A
single backslash does too in a path that starts as Windows writes one (`.\`,
`..\` or `C:\`), as a raw string has it. Drive paths (`C:\…`) are read as well
as relative ones; no other absolute path is.

Paths is a first-party plugin, off by default while the plugin API is in
preview. It asks for three capabilities:

- `language`, to offer completions, locations and inlay hints;
- `buffer.read`, to read the literals;
- `fs.read:workspace`, to list and measure files in the open folders.

It writes nothing, runs no programs and makes no network requests.

## Settings

```toml
[plugins."tenmoku.paths"]
languages = ["rust", "typescript"]   # the languages whose literals are read
trigger_characters = ["/"]           # typing one asks for completions
```

By default the common languages with string literals are read, and `/` and `\`
ask for completions.

## Building

```zsh
rustup target add wasm32-wasip2   # once
./build.zsh                       # arguments go to cargo, such as --offline
cargo test                        # reading the literals, natively
```

`build.zsh` builds the crate for `wasm32-wasip2` and copies the component to
`paths.wasm`, which `extension.toml` names and the repository keeps, since CI
doesn't build guests. `crates/fe-workbench/tests/first_party_paths.rs` loads it
in the editor's plugin host. Rebuild it after any change here, to the WIT or to
the host's world.

To try it, install this folder with **Extensions: Install from File or
Folder**. It isn't listed in the signed index yet (no `registry.toml`): the
registry's archive doesn't carry a plugin's settings schema.

## Licence

Apache-2.0, like Tenmoku. No third-party assets.
