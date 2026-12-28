# Tenmoku

Tenmoku is a native code editor for macOS, Windows and Linux, written in Rust
on [GPUI](https://www.gpui.rs/) (rendered with Metal on macOS). It is a small, curated
editor with the parts of an IDE you reach for every day (a project tree,
language-server features, git, a terminal) and no embedded web runtime. 69 languages come as grammar extensions, beside the
built-in ones. More at [tenmoku.dev](https://tenmoku.dev); the user guide is at
[tenmoku.dev/docs](https://tenmoku.dev/docs). It is
pre-1.0: expect rough edges, and settings and the plugin API may change.

## Install

Releases are built for four platforms: macOS on Apple Silicon, Windows x64,
Windows ARM64 and Linux x86_64. macOS is the supported platform; Windows and
Linux are less tested. Download from the
[Releases page](https://github.com/tenmoku-editor/tenmoku/releases);
[docs/release/platforms.md](docs/release/platforms.md) lists each download and
has the full steps.

**macOS.** The app is signed with a Developer ID and notarized by Apple.
Download `Tenmoku-<version>-macos-arm64.zip`, unzip it and move `Tenmoku.app`
to `/Applications`. The executable inside the bundle is
`Tenmoku.app/Contents/MacOS/tenmoku`.

**Windows.** Run `Tenmoku-<version>-windows-x64-Setup.exe` (or `-arm64-` on an
ARM PC). The installer has no publisher certificate, so SmartScreen shows
"Windows protected your PC": click **More info** > **Run anyway**. Your browser
may first say the file "isn't commonly downloaded": choose **Keep**.

**Linux.** Download `Tenmoku-<version>-linux-x86_64.AppImage`, then
`chmod +x` it and run it.

**Updates.** macOS updates through Sparkle: it checks daily unless
`update.automatic_checks` is off, and **Check for Updates…** checks now. On
Windows (Setup.exe install) and Linux (AppImage), **Check for Updates…** updates
in place through Velopack when the release's feed is signed with Tenmoku's
update key. Otherwise, including the portable zip and tar.gz, it asks GitHub for
the latest stable release and its Download button opens the release page. All
platforms are on the Stable channel by default; see
[docs/release/channels.md](docs/release/channels.md) for Preview, and
[docs/release/macos-signing.md](docs/release/macos-signing.md) for how macOS
releases are signed.

## Build from source

You need macOS on Apple Silicon, the Xcode command line tools and
[rustup](https://rustup.rs/). [rust-toolchain.toml](rust-toolchain.toml) pins
the Rust version, and rustup installs it on the first build.

```zsh
git clone --recurse-submodules https://github.com/tenmoku-editor/tenmoku.git
cd tenmoku
cargo build --release -p fastedit      # produces target/release/tenmoku
scripts/bundle-macos.sh                # produces target/bundle/Tenmoku.app
```

For an existing checkout, run `git submodule update --init` after pulling
to get the pinned Kiln framework.

The Cargo package is still named `fastedit` and the crates `fe-*`; the binary is
`tenmoku`. `scripts/bundle-macos.sh` does not run cargo; see its `--help`. To
run without bundling, use `cargo run --release -p fastedit -- path/to/project`.

## Platform support

- **macOS on Apple Silicon**: the supported platform. Releases are Developer ID
  signed and notarized, and update through Sparkle.
- **Windows (x64 and ARM64) and Linux (x86_64)**: released on Stable with the
  same version, built and tested in CI (`.github/workflows/ci.yml`) but less
  tested than macOS. Windows builds have no publisher certificate, so
  SmartScreen warns. They update through Velopack (see [Install](#install)).
  For Windows build notes, see [CONTRIBUTING.md](CONTRIBUTING.md).

## Features

- **Syntax**: tree-sitter highlighting, indentation, folding and injections.
  Built in: Rust, Python, JavaScript, TypeScript and TSX, Go, C, Java, Lua,
  HTML, CSS, JSON, JSON5, TOML, YAML, XML, INI, CSV, Markdown, Bash,
  Dockerfile, Make, Just, diff and the git file formats.
- **More languages**: Kotlin, C#, Swift, SQL, PHP, Ruby and many more, grouped
  in packs such as JVM, Web, Mobile and Data, install from the
  [Tenmoku registry](https://github.com/tenmoku-editor/registry) the first time
  a file of one opens. The [language pack](docs/release/language-pack.md)
  tarballs are the same files for machines that can't reach GitHub.
- **Language servers**: rust-analyzer, pyright, typescript-language-server (or
  typescript-go), gopls, the CSS server, LemMinX (XML), jdtls, kotlin-lsp,
  csharp-ls and the Lean 4 server (`lake serve`),
  found on your `PATH`, with diagnostics, hover, completion, go to definition,
  references, rename, code actions, inlay hints, code lenses, semantic
  highlighting and format on save. For C#, run
  `dotnet tool install --global csharp-ls` (needs the .NET 10 SDK) and put
  `~/.dotnet/tools` on your `PATH`; Razor (`.cshtml`, `.razor`) gets no server
  ([decision](docs/decisions/2pj9dv7s78-csharp-server.md)). For Lean, install
  elan with `curl https://elan.lean-lang.org/elan-init.sh -sSf | sh`; open the
  Lake project's own folder (a project in a subfolder of the opened folder
  loses its imports), build or fetch its dependencies first (opening a file
  builds out-of-date imports), expect a slow first start to hit the 30 s
  initialize timeout, and there is no goal view yet
  ([decision](docs/decisions/0gv784tycy-lean-server.md)). For XML, XSD, WSDL,
  SVG and XSLT (validation against schemas, schema-driven completion, hover,
  go to definition), download your machine's `lemminx-<platform>.zip` (say
  `lemminx-osx-aarch_64.zip`) from the
  [vscode-xml releases](https://github.com/redhat-developer/vscode-xml/releases),
  unzip it and put the binary on your `PATH` as `lemminx`; no Java needed. On
  macOS, if Gatekeeper refuses it, run `xattr -d com.apple.quarantine` on it.
  To run the Java uber jar instead, set `[lsp.servers.lemminx]`
  `command = "java"` and `args = ["-jar", "/path/to/org.eclipse.lemminx-uber.jar"]`
  ([decision](docs/decisions/k8wtx096gg-lemminx-server.md)).
- **Navigation**: peek definition and references, symbol picker, workspace
  symbols, project tree, find and replace, project-wide search.
- **Editing**: multiple cursors, soft wrap, sticky scroll, minimap.
- **Vim mode**: remaps, ex commands, macros and marks, see [docs/vim.md](docs/vim.md).
- **Git**: gutter change bar, line blame, diffs, stash, branch create and switch.
- **Terminal** and **Markdown preview**.
- **Claude chat** panel (needs your own Anthropic API key).
- **Themes**: Yohen and Hakuji (the defaults), Kohiki (warm paper, softer than
  Hakuji's white), Tenmoku Dark, Light and Ember, Dark Modern, Dark 2026,
  Light 2026, the four Catppuccin flavours and Monokai; dark and light can
  follow the system.
- **Extensions** for themes and grammars, and a preview of WebAssembly plugins,
  off by default: see [docs/plugins/authoring.md](docs/plugins/authoring.md).
- **Setup wizard** on first launch, and a `tenmoku` command line:
  `tenmoku [options] [path[:line[:column]] ...]`, with `--new-window` and
  `--wait` (block until the files' tabs close, useful as `$EDITOR`).

Every setting, with its default, is in
[crates/fe-config/settings-template.toml](crates/fe-config/settings-template.toml).
Settings reload when you save the file.

## Documentation

- [CONTRIBUTING.md](CONTRIBUTING.md): how to contribute
- [TESTING.md](TESTING.md) and [PERF.md](PERF.md): how the editor is tested and measured
- [docs/vim.md](docs/vim.md): vim mode
- [docs/plugins/authoring.md](docs/plugins/authoring.md): writing a plugin
- [docs/release/language-pack.md](docs/release/language-pack.md): the offline language pack
- [docs/release/macos-signing.md](docs/release/macos-signing.md): signing and releases
- [Kiln](https://github.com/tenmoku-editor/kiln), the app framework pinned in `kiln/`

## License

Tenmoku is licensed under the Apache License 2.0, see [LICENSE](LICENSE).
Third-party components and their licences are listed in [NOTICE](NOTICE) and
[THIRD_PARTY.md](THIRD_PARTY.md).
