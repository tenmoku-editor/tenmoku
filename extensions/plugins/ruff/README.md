# Ruff

Formats and checks Python with [Ruff](https://docs.astral.sh/ruff/), built into
the plugin: nothing to install, no `ruff` on the machine.

A spike (T2471): it isn't in the signed index, isn't installed by default, and
its component isn't checked in. What it measured is in
`docs/decisions/scg7yrj6cd-ruff-wasm-spike.md`.

- **Format Document** on a Python file formats it as `ruff format` does,
  through the editor's formatting API. A language server or a
  `[formatters.python]` command, if there is one, formats first.
- **Problems.** Each Python file open is checked as `ruff check` does when it
  opens and after it changes; what Ruff finds shows as the file's diagnostics,
  from `ruff`. Ruff's fixes aren't offered yet: that takes a `language`
  provider's code actions, which the spike didn't build. A file saved as
  Python, or switched to it, is checked from then on; one switched away loses
  its diagnostics. When many files need checking at once (a settings save, or
  the editor dropping events), the focused file is checked first and the rest
  in a background job, "Checking Python with Ruff" in Runs.
- **Settings.** Ruff's own: the closest `.ruff.toml`, `ruff.toml` or
  `pyproject.toml` with a `[tool.ruff]` table, up from the file, with its
  `extend`s; else Ruff's defaults. Only files in the open folders can be read,
  and `~/.config/ruff` isn't. Saving a settings file, or a file one extends,
  applies it. With `force-exclude`, files the settings exclude are left alone,
  as Ruff leaves them.

## Capabilities

- `commands`, `buffer.read` and `buffer.write`, for the formatter;
- `decorations`, for the diagnostics;
- `jobs`, to check many files at once in the background;
- `fs.read:workspace`, to read Ruff's settings files.

It writes no file, runs no programs and makes no network requests.

## Building

```zsh
rustup target add wasm32-wasip2   # once
./build.zsh                       # arguments go to cargo, such as --offline
cargo test                        # what needs no host, natively
```

`build.zsh` builds the crate for `wasm32-wasip2` and copies the component to
`ruff.wasm`, which `extension.toml` names; `.gitignore` keeps it out of the
repository. The Ruff crates are pinned in `Cargo.toml` to one release (0.17.7).

`tests/parity.rs` compares the plugin's format and check with native `ruff` on
the sample projects in `tests/fixtures`, and is skipped unless `ruff` on `PATH`
is that release: `uv tool install ruff==0.17.7`, or put a venv's `bin` first on
`PATH`.

## Licence

Apache-2.0, like Tenmoku. Ruff, which the component is built from, is MIT
(Astral Software Inc.); its crates and their dependencies keep their own
licences.
