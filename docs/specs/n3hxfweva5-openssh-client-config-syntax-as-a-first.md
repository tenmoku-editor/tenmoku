---
task_uid: "01m8taxs26wj8pewn3hxfweva5"
task: "T2277"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh ssh_config passes, including wasm_parity every_extension_highlights_its_sample for ssh_config"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed) and cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.ssh_config covers every construct in the spec's sample list and parses with no ERROR or MISSING node; the read golden colours Host/Match criteria and patterns, keywords, values, tokens and comments, and the ProxyCommand and Match exec arguments as bash"
    required: true
    manual: false
  - id: "C4"
    text: "grammar-source.toml pins tree-sitter-grammars/tree-sitter-ssh-config 0c35b243392268f48fd096607da192d76c843398 with LICENSE (MIT) verbatim; extension.toml claims file_names [ssh_config] only (not sshd_config); nothing under crates/ changes; THIRD_PARTY.md has one appended ssh_config row"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench grammar_file_icons passes"
    required: true
    manual: false
---

# OpenSSH client config syntax as a first-party WebAssembly grammar (extensions/grammars/ssh_config)

# OpenSSH client config syntax as a first-party WebAssembly grammar (extensions/grammars/ssh_config)

User request (grammar gap study, 2026-12-01: SSH config is in
nvim-treesitter as `ssh_config`). One new directory,
`extensions/grammars/ssh_config/`, following `extensions/grammars/README.md`
and the existing grammars (`extensions/grammars/nginx/` is the nearest: a
keyword-per-line server config format).

## This language

- Grammar: https://github.com/tree-sitter-grammars/tree-sitter-ssh-config,
  directory `src` (the one nvim-treesitter uses). Pin
  `0c35b243392268f48fd096607da192d76c843398` (HEAD, 2026-07-24; version
  0.5.0). Export `tree_sitter_ssh_config`, so `grammar = "ssh_config"`,
  `wasm = "tree-sitter-ssh-config.wasm"`. ABI 15. No scanner. `parser.c` is
  about 1.2 MB (its keyword list is enumerated).
- Licence: MIT (`LICENSE`); copy it verbatim.
- Client config only: the grammar enumerates `ssh_config` keywords, so
  `sshd_config` (server keywords such as `PermitRootLogin`) would parse with
  errors. Don't claim `sshd_config`.
- File claims: `file_names = ["ssh_config"]` (`/etc/ssh/ssh_config`). The
  usual file, `~/.ssh/config`, is named just `config`, which a manifest can't
  claim: the batch's mappings card adds the path rules `.ssh/config` and
  `ssh_config.d/*.conf` -> `ssh_config` to fe-syntax, used once this language
  is installed. This card doesn't depend on it; don't touch `crates/fe-syntax`
  here. Shebangs: none. Sample: `test/sample.ssh_config` (a sample's name
  only has to start with `sample.`; check `every_extension_is_well_formed`
  accepts it, else block with its message).
- Comments: `line_comment = "#"`.
- `parity_needs`: none (the injections are into `bash`, a built-in).
- Queries: adapt upstream's `queries/highlights.scm` and
  `queries/injections.scm` at the pin (MIT, same repository). The injections
  put `bash` into `Match exec` arguments and `ProxyCommand`,
  `LocalCommand`, `RemoteCommand` and `KnownHostsCommand` values; keep them.

## The sample (`test/sample.ssh_config`)

`Host` blocks with several patterns and a negated one (`!bastion`), `Match
host … exec "test -f ~/.x"`, `Include ~/.ssh/config.d/*`, `HostName`, `User`,
`Port`, `IdentityFile ~/.ssh/id_ed25519` with `%d`/`%h` tokens,
`IdentitiesOnly yes`, `ProxyJump`, `ProxyCommand ssh -W %h:%p bastion`,
`LocalForward 8080 localhost:80`, `ServerAliveInterval 60`,
`StrictHostKeyChecking accept-new`, `SetEnv FOO=bar`, `SendEnv LANG LC_*`,
`ControlMaster auto`/`ControlPath`/`ControlPersist 10m`, keyword=value
spelling and mixed-case keywords, a `Host *` defaults block last, `#`
comments.

## Requirements (as every first-party grammar card)

- `grammar-source.toml` in the git form (`git`, `rev` = the full 40-hex
  commit above, `src`, `grammar`), with a comment line per key as the
  existing directories have. Take `grammar` from the `tree_sitter_<x>` export
  in `parser.c`, which also fixes `wasm = "tree-sitter-<x>.wasm"` (`-` for
  `_`). Confirm `LANGUAGE_VERSION` in `parser.c` before pinning.
- `LICENSE` (and any `LICENSE-*`/`NOTICE`) copied verbatim from the grammar at
  that commit; a `LICENSE.md` upstream is copied to `LICENSE` (the well-formed
  check admits only `LICENSE`, `LICENSE-*` and `NOTICE`). Queries taken from
  nvim-treesitter are Apache-2.0: add `LICENSE-APACHE` and say so, as
  `extensions/grammars/kotlin/` does. Don't copy Helix or Zed queries
  (MPL-2.0 or mixed).
- `extension.toml`: `id = "tenmoku.grammar_ssh_config"`, `name = "SSH config syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "ssh_config"`, the extensions, file
  names, shebangs and comment tokens above, and `earlier_patterns_win`
  matching the query's convention (tree-sitter style: true; nvim style:
  false). No `packs` and no other new keys.
- `highlights.scm`: self-contained (inline anything a `; inherits:` line pulls
  in, adapted to this grammar's node names); every capture one of fe-syntax's
  highlight names or a more specific one (`crates/fe-syntax/src/highlight.rs`
  `NAMES`/`ALIASES`); a predicate-only capture starts with `_`. Drop patterns
  using predicates or directives fe-syntax doesn't support (`#offset!`,
  `#gsub!`, `#has-ancestor?`, `#set! priority`, `#lua-match?` unless rewritten
  as `#match?`, `#is?`/`#is-not?`) rather than leaving them inert. The header
  says where the file came from, at which commit, under what licence, and
  what changed (`extensions/grammars/astro/` is the model).
- `injections.scm`: only injections into languages that exist (built-ins, or
  first-party directories listed in `parity_needs`); a comment-only file if
  none. No locals, folds, indents or outline queries.
- `test/sample.ssh_config`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.ssh_config.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh ssh_config`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `ssh_config` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table, giving the source as `grammar-source.toml`
  does and the licence, and naming in that licence cell every adapted query
  source with its commit and licence (as the astro, svelte and hlsl rows do).
  Add nothing to "Code copied or adapted into this repository" (settled on
  T1463), and don't touch NOTICE. Append only. `THIRD_PARTY.md` is in
  `regatta.toml`'s `shared_append_only`, which is why it isn't in scope.
- File icon: the icon rows for this language's extensions and file names
  land ahead of it in the batch's icon card (this card depends on it), as
  T2263 mapped Pascal and pip requirements ahead. Don't edit
  `kiln/crates/kiln-ui/src/file_icons_tinted.rs` here; if T2263's guard
  `tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon`
  (fe-workbench) fails for this language, block with its message.
- Change nothing outside this card's scope and that appended row. If the
  module won't load (ABI, the table validator in
  `vendor/tree-sitter/src/wasm_store.c`, a libc import the wasm stdlib lacks —
  `vendor/tree-sitter/src/wasm-stdlib/imports.txt` lists what it has — over
  `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline), or a built-in or another
  directory already claims an extension, block the card with the exact error:
  fixing fe-syntax, the vendored tree-sitter or the build script is out of
  scope. (Memory: c-sharp once tripped the validator's supertype check; the
  build passing is the test.) Writing a grammar from scratch is not this
  card's job either.

## Checks

```sh
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh ssh_config   # then read the golden
scripts/build-grammar-wasm.sh ssh_config
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- Added only `extensions/grammars/ssh_config/` and the `THIRD_PARTY.md` row,
  following the nginx directory; no new helpers or code. Queries are
  upstream's; the one change is `*`/`?` as `@string.special`.
- Upstream grammar limitations at the pin, which the sample avoids:
  - a trailing `#` comment after a keyword line inside a `Host` or `Match`
    block is an `ERROR` (it parses on the `Host` line itself);
  - an unquoted `bind_address:port` first argument to `LocalForward`
    (`127.0.0.1:5432 db:5432`) is an `ERROR`; `*:5432` parses.
