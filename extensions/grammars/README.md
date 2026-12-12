# First-party WebAssembly grammars

Each directory here is one language the app can install as an extension
(`tenmoku.grammar_<language>`), its grammar compiled to WebAssembly. A
directory is all a language takes: nothing lists the languages.

- `scripts/build-grammar-wasm.sh` builds each directory's module into
  `target/grammar-wasm/`, then runs `crates/fe-syntax/tests/wasm_parity.rs`'s
  `every_extension_highlights_its_sample`.
- `wasm_parity.rs`'s `every_extension_is_well_formed`, in the gate, checks each
  directory (below).
- The app offers a language from the registry's signed index
  (`crates/fastedit/src/grammar_registry.rs`, `grammar_install.rs`), not from
  anything compiled in from these directories.
- `scripts/package-language-pack.sh` packs each into the language pack.
- `scripts/build-grammar-registry.sh`, after the wasm build, writes each
  language's registry artifact, the registry's `index.json` and each pack's
  tarball into `target/registry/` (`crates/fe-registry`, `registry.toml`
  below).

Publishing happens on merge to main (`.github/workflows/grammars.yml`): it
builds the wasm and publishes the registry's index and artifacts. Nothing is
recorded in this repository.

## Adding a language

Make `extensions/grammars/<language>/`, where `<language>` is the name
fe-syntax and injections will call it (lowercase, such as `ocaml`; not a
built-in language's), holding:

| File | What it is |
|---|---|
| `grammar-source.toml` | Where the grammar's source is (below). |
| `extension.toml` | The extension's manifest (below). |
| `highlights.scm` | The highlight query. |
| `injections.scm` | The injection query; comments only if it has none. |
| `indents.scm` | Optional: the indent query, for indent on Enter ([below](#the-queries)). `extension.toml` names it as `indents`. |
| `LICENSE` | The grammar's licence text. |
| `LICENSE-*`, `NOTICE` | Optional: another licence's text, such as a query's (Kotlin's `LICENSE-APACHE`). |
| `*.patch` | Optional: fixes to the grammar's source, each listed in `grammar-source.toml`'s `patches` ([below](#patching-a-grammars-source)). |
| `test/sample.<extension>` | A sample file, which should use most of the language. |
| `test/sample.<extension>.golden` | Its highlights, which the script writes. |

Nothing else: no module (`*.wasm`), and no other file or directory. Then
append the language's row to `THIRD_PARTY.md`'s "Grammars shipped as
WebAssembly", giving the source as `grammar-source.toml` does and the licence.

Give every extension and file name the manifest claims an icon in the default
icon set: a glyph row (`ICON_EXTENSIONS` or `ICON_NAMES`) and a tint row
(`EXTENSIONS` or `FILE_NAMES`) in `kiln/crates/kiln-ui/src/file_icons_tinted.rs`,
and the language's row in `kiln/crates/kiln-ui/src/tests/tinted_grammar_icons.rs`.
Where the language has no mark of its own, its family's glyph will do (`braces`
for a template language, `parentheses` for a Lisp, `gpu` for a shader language;
`docs/design-language.md`'s Icons section lists them). Without them fe-workbench's
`tests::grammar_file_icons` fails. That's all: no script, workflow or other Rust
table changes.

One grammar may back several languages: each gets its own directory, with the
same `grammar-source.toml` source (`wasm_parity.rs` requires it) and its own
queries and sample. They share one module, which the build script builds once.
tree-sitter-embedded-template is the example: ERB and EJS are two directories
with `grammar = "embedded_template"`, differing in their injections.

### Injection-only languages

A language may exist only to be injected: tree-sitter-php's `php_only`, PHP
with no `<?php` tag, which Blade injects for `{{ $x }}`. Its directory is a
normal one, with `extensions = []` and no `file_names`, and its sample is
named for what it is (`test/sample.php`). `wasm_parity.rs` allows that only
when another directory's `injections.scm` sets it as `injection.language`
with `#set!` (`(#set! injection.language "php_only")`; the key may be quoted,
and a capture may come anywhere among its arguments), not by a capture's text, which isn't known
until a file is parsed; otherwise nothing would ever install it.

It's never offered on its own. Installing a first-party language, by the
prompt or the language pack, also installs each
injection-only first-party language its `injections.scm` names (and theirs in
turn) that's in the index and not yet installed, under the same consent; the
offer's size counts those still to install. If one fails, the install fails
with its error and writes nothing. The prompt's install finishes once every
one the language needs has registered, so its tabs highlight with them; past
a minute it warns and keeps waiting, and once they've all registered it
highlights the language's open tabs again. An injection-only
language counts as installed by its directory, not by having registered. Uninstalling the language leaves them installed. A language
injected but not installed stays plain, as any other.

### grammar-source.toml

One key per line, each value a plain string (or a one-line list) with
nothing after it on the line: a comment goes on a line of its own. It's in
one of these forms.

A commit of a GitHub repository whose tree has the generated `parser.c`:

```toml
git = "https://github.com/tree-sitter/tree-sitter-ocaml"
# The full 40-hex commit.
rev = "3b2e14e0697d405c9aa0beddfa09b71f45abc504"
# The directory holding parser.c, relative to the repository.
src = "grammars/ocaml/src"
# The export tree_sitter_<grammar>.
grammar = "ocaml"
```

The script fetches exactly that commit, whole, into
`target/grammar-src/<language>-<rev>/` and reuses it after: a scanner may
include a file outside `src/` (OCaml's includes `../../common/scanner.h`).

A crates.io archive, for a grammar whose repository has no generated
`parser.c`:

```toml
registry = "crates.io"
crate = "tree-sitter-zig"
version = "1.1.2"
# The .crate's SHA-256.
sha256 = "ab11fc124851b0db4dd5e55983bbd9631192e93238389dcd44521715e5d53e28"
# Relative to the crate's root.
src = "src"
grammar = "zig"
```

The script downloads `https://static.crates.io/crates/<crate>/<crate>-<version>.crate`
and checks its SHA-256 before it unpacks it. crates.io's API lists each
version's `checksum`, which is this hash; check it against your own download.

An npm package, for a grammar whose repository doesn't commit its
`parser.c` but whose published package carries it (tree-sitter-vba):

```toml
registry = "npm"
package = "tree-sitter-vba"
version = "0.14.5"
# The package tarball's SHA-256.
sha256 = "bef4d31018598e68001b7000b6499ccbaa8838c005fddcb431aade0b0b2bfce5"
# Relative to the package's root.
src = "vba/src"
grammar = "vba"
```

The script downloads `https://registry.npmjs.org/<package>/-/<package>-<version>.tgz`
and checks its SHA-256 before it unpacks it (npm's tarballs hold one top-level
`package/` directory, which `src` is relative to). Check the hash against your
own download; `npm view <package>@<version> dist.integrity` is the same
tarball's SHA-512.

The first eight languages have a third form, `crate` and `version` with no
`registry`: the crate `Cargo.lock` pins, whose source cargo has, so their
wasm is the grammar fe-syntax links natively. Use it only for a language
fe-syntax also builds in.

Each form may add `parity_needs = ["sql"]`: other directories' languages
the sample injects. The script builds them too, and the test registers them
under their names, so that the injections resolve (PHP's heredoc `<<<SQL`).

Each form may also add `patches` ([below](#patching-a-grammars-source)).

The module is `tree-sitter-<grammar>.wasm`, with `-` for `_`: the loader
finds the export by the file's name. Only `parser.c` and a C `scanner.c` are
compiled; a grammar with a C++ `scanner.cc` isn't supported.

### Patching a grammar's source

For a bug in the pinned source that no upstream commit has fixed, such as a
scanner's memory error, keep a small patch in the language's directory and
list it:

`patches = ["scanner-realloc.patch"]`

- Each entry is the name of a `.patch` file beside `grammar-source.toml`
  (letters, digits, `_`, `.` and `-`, not starting with `.` or `-`), on that
  one line. A directory's `.patch` files are exactly the ones it lists.
- A patch is a `git diff` whose paths are from the source's root, the
  directory `src` is relative to (`a/src/scanner.c`, `b/src/scanner.c`). Text
  above its first `diff --git` line is ignored: say there what it fixes.
- The script copies the whole source, applies the patches to the copy with
  `git apply`, in the order listed, and compiles that. The fetched source,
  cargo's and `vendor/`'s are never changed. A language with no `patches` is
  compiled where its source is.
- A patch that doesn't apply fails the build, naming the patch and the source,
  as does `patches` written any other way or naming a file that isn't there.
  After moving the pin, drop each patch upstream now has, and redo the rest
  against the new source.
- Directories sharing a grammar must list the same patches, with the same
  contents.
- Record the bug in `docs/decisions/`, ready to report upstream (Luau's
  `luau-scanner-realloc.md`).

Don't patch a language fe-syntax also builds in this way: its native grammar
would differ from its wasm. Patch its crate under `vendor/` instead.

### extension.toml

```toml
id = "tenmoku.grammar_ocaml"
name = "OCaml syntax"
# MAJOR.MINOR.PATCH: the grammar's version, where it has one.
version = "1.0.0"
# The grammar's SPDX licence.
license = "MIT"

[engine]
tenmoku = "1.0"

[[contributes.grammars]]
language = "ocaml"
wasm = "tree-sitter-ocaml.wasm"
extensions = ["ml"]
highlights = "highlights.scm"
injections = "injections.scm"
```

`id` and `language` are the directory's name, and `highlights` and
`injections` are those file names, which the installer writes. A grammar with
an indent query adds `indents = "indents.scm"`, on a line of its own: the
registry leaves that line out of the language's entry for apps from before
indents (`docs/decisions/r3txg04bqv-indents-in-the-registry.md`). The grammar
may also have `file_names` (whole names, such as `Gemfile`),
`earlier_patterns_win` and `license`, as any extension's may, and `packs`
(below)
(`crates/fastedit/src/config.rs`'s `ExtensionGrammar`); any other key fails
`grammar_install_tests::every_first_party_manifest_parses`. A grammar may
claim only `file_names` (`gomod`'s `go.mod`): it's offered when a file of that
name opens. No extension or file name may be a built-in language's or another
directory's. An extension
may be compound, such as `blade.php` for `x.blade.php`: it's a claim of its
own, and wins over any language's plain `php`.

### packs

A grammar's `packs`, as `packs = ["jvm", "mobile"]`, are the registry packs
it's offered in: named lists of languages, offered together, each with an
offline tarball. A pack is metadata only; the download is still one
language. The first pack listed is the language's main pack, the one the
app offers with it. A language may be in several packs, or in none (it's
then only in the tarball with every language, and the registry's generator
warns).

`registry.toml` defines the packs, by name and description; a pack it
doesn't define fails `crates/fe-registry`'s `every_first_party_pack_is_defined`
and the generator. Membership is only ever in the languages' `extension.toml`.
The packs:

| Pack | For |
|---|---|
| `shells` | Shell languages |
| `web` | Languages of web servers and templates (PHP, Ruby) |
| `infra` | Infrastructure as code, build files and deployment |
| `functional` | Functional languages (Scala) |
| `jvm` | JVM languages (Kotlin, Scala) |
| `dotnet` | .NET languages (C#) |
| `systems` | Systems languages (C++) |
| `mobile` | Languages of phone apps (Kotlin, Swift) |
| `data` | Languages for data (SQL) |
| `docs` | Markup and documentation formats |
| `shaders` | GPU shader languages |
| `hardware` | Hardware description languages |
| `config` | Configuration file formats |
| `scripting` | Scripting languages (Ruby) |

A pack no language lists isn't in the index. Adding a pack is adding its
`[packs.<name>]` to `registry.toml`: lowercase letters, digits and `-`.

### The queries

Start from the grammar's own `queries/` or another editor's, and say in a
comment at the top where the file came from, at which commit, and under what
licence (Kotlin's `highlights.scm` is an example). If that licence isn't the
grammar's, add its text as `LICENSE-<name>`.

`indents.scm` is optional. Without it, Enter copies the previous row's
indentation, as before. With it, `crates/fe-syntax/src/indent.rs` suggests
each new row's level from the tree, as for its built-in languages (its module
comment gives the rules, and where they differ from nvim-treesitter's): adapt
nvim-treesitter's `indents.scm` for the grammar if there is one. Brackets
`(`, `[` and `{` need no captures. Its captures may be only `@indent.begin`,
`@indent.end`, `@indent.branch`, `@indent.dedent`, `@indent.auto`,
`@indent.ignore` and `@indent.zero`, or start with `_`; its properties
`#set! indent.immediate` and `#set! indent.start_at_same_line`; and its
predicates tree-sitter's own (`#eq?`, `#match?`, …) and `#kind-eq?`,
`#not-kind-eq?`, `#has-parent?` and `#not-has-parent?`. A query that doesn't
compile against the grammar, or has another capture or predicate, leaves the
installed language without indents (logged with its extension ID).
Two `_` captures name the `if` a branch lines up with when the tree doesn't,
as for an `else` with no body yet inside an error: `@_indent.opener` on the
`if` and `@_indent.follows_opener` on the branch. The row of the branch lines
up with the last opener before it that's indented no more than it, and Enter
after a branch with no body goes a level in from it. An app from before they
existed ignores them, as it does any `_` capture.
`every_extension_is_well_formed` checks the file by its text: named as
`indents = "indents.scm"` exactly when the directory has it, with only those
captures. The module check the script runs, `every_extension_highlights_its_sample`,
registers the module with it and fails a query that doesn't compile.

Every capture in `highlights.scm` must be one of fe-syntax's highlight names, or a more specific
one (`@function.method.call` is `function.method`): see `NAMES` and `ALIASES`
in `crates/fe-syntax/src/highlight.rs`. A capture used only by a predicate
starts with `_` (`@_name`); rename others the editor has no colour for, such
as Neovim's `@spell`, the same way, or drop them.

### The sample and its golden file

```sh
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh ocaml   # writes test/sample.ml.golden
scripts/build-grammar-wasm.sh ocaml                   # checks it
```

The golden file has one highlight span a line, in the format of
`crates/fe-syntax/src/tests/golden.rs`. Read it before committing: it's what
the language looks like in the editor. The sample must parse with no `ERROR`
or `MISSING` node.

Then the gate's checks:

```sh
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
```

### Running the script

- It needs wasi-sdk's clang: `WASI_SDK`, else `~/.cache/tree-sitter/wasi-sdk`,
  where the tree-sitter CLI keeps it. With neither, it downloads the wasi-sdk
  `.github/workflows/grammars.yml` pins, for macOS (arm64 or x86_64) or Linux
  (x86_64 or arm64), and checks its SHA-256.
- `GRAMMAR_JOBS` caps the clang processes at once (default half the cores).
- Naming languages, as arguments or as `GRAMMAR_LANGUAGES=ocaml,zig`, builds
  and checks only those (and their `parity_needs`); with none, every one.
- A language fe-syntax also builds in (the first eight) is checked against the
  built-in's sample, `crates/fe-syntax/tests/golden/<language>.*`, so its wasm
  highlights as the native grammar does; `UPDATE_GOLDEN=1` doesn't touch
  those.
