---
task_uid: "01m8tbj63s0wbpjykh4t3ae2cf"
task: "T2282"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh puppet passes, including wasm_parity every_extension_highlights_its_sample for puppet"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes, with (\"pp\", [\"pascal\", \"puppet\"]) in SNIFFED_EXTENSIONS; cargo nextest run -p fastedit grammar_install passes"
    required: true
    manual: false
  - id: "C3"
    text: "fe-syntax test pp_file_sniff passes: language_name_for_pp_file's Puppet and Pascal signals and traps, and every cell of the spec's .pp table (neither, puppet only, pascal only, both; either registration order): Puppet takes a .pp file only on a Puppet signal, unsure goes to pascal if loaded else no path language, a surely-said language that isn't loaded leaves it plain; modeline and association still win; the .pp sniff edge cases a person moved to follow-up T2380 on 12-06 (comment contents read by the other language, Pascal #13/#$0D char codes and backslashes, brace comments versus Puppet blocks, chained collectors) are known limits here and not part of this criterion"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-syntax passes with m_file_sniff, m_file_missing_grammar and m_file_sniff_lexing unchanged (.m behaviour is the same)"
    required: true
    manual: false
  - id: "C5"
    text: "fe-workbench tests::grammar_prompt_pp_file passes (Puppet offered only for Puppet-looking .pp, never for Pascal-looking or unsure ones; the open Puppet-looking tab is drawn as puppet once it registers) and tests::file_associations_redetect::grammar_prompt_m_file still passes; the .pp sniff edge cases a person moved to follow-up T2380 on 12-06 (comment contents read by the other language, Pascal #13/#$0D char codes and backslashes, brace comments versus Puppet blocks, chained collectors) are known limits here and not part of this criterion"
    required: true
    manual: false
  - id: "C6"
    text: "test/sample.pp covers every construct in the spec's sample list except heredocs and /regex/ node names, which the pinned tree-sitter-puppet 15f1929 cannot parse (no heredoc rule or scanner; node_name is identifier|string|default; both gaps recorded in Implementation notes), and parses with no ERROR or MISSING node; the read golden colours classes, defines, nodes, resource types and titles, attributes, variables, interpolation, selectors, functions and comments"
    required: true
    manual: false
  - id: "C7"
    text: "grammar-source.toml pins tree-sitter-grammars/tree-sitter-puppet 15f192929b7d317f5914de2b4accd37b349182a6 with LICENSE (MIT) verbatim; extensions/grammars/pascal is untouched; THIRD_PARTY.md has one appended puppet row"
    required: true
    manual: false
  - id: "C8"
    text: "cargo nextest run -p fe-workbench grammar_file_icons passes"
    required: true
    manual: false
---

# Puppet syntax as a first-party WebAssembly grammar (extensions/grammars/puppet), sharing .pp with Pascal by the file's content

# Puppet syntax as a first-party WebAssembly grammar (extensions/grammars/puppet), sharing .pp with Pascal by the file's content

User request (grammar gap study, 2026-12-01: Puppet is in nvim-treesitter).
One new directory, `extensions/grammars/puppet/`, following
`extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/hcl/` and `extensions/grammars/rego/` are the nearest:
declarative infrastructure languages), plus a content sniff for `.pp`.

## `.pp` is Pascal's too: the content decides (user decision 1b, 12-01)

T2125 (Pascal/Delphi, lent to argon, not landed; scope
`extensions/grammars/pascal/**` only) claims `pas`, `pp`, `dpr`, `dpk`, `lpr`.
Both keep `.pp`, and fe-syntax picks between them by the file's start, the
way `.m` is split between `objc` and `matlab` today. This card must work
whether or not T2125 has landed, and doesn't touch Pascal's directory.

### How `.m` works on main (follow it)

- `crates/fe-syntax/src/sniff.rs` `language_name_for_m_file`: `objc`,
  `matlab` or `None` (unsure) from the first `SNIFF_BYTES` (512) of the text.
- `crates/fe-syntax/src/detect.rs`: `M_FILE_LANGUAGES`, `m_file_language`
  (after the path: the sniffed language if loaded, `objc` when unsure, else
  the path's), `m_file_missing_language` (public: the sniffed language when
  it isn't loaded, so `detect_language_associated` leaves the file plain and
  the prompt offers that grammar) and `is_bare_m_file` (no compound owner).
  A modeline and `files.associations` still win (checked first).
- `crates/fe-syntax/tests/wasm_parity.rs` `SNIFFED_EXTENSIONS` lets exactly
  that pair of directories share the extension (`is_sniffed`).
- `crates/fe-workbench/src/grammar_prompt.rs`: `offer_for` offers
  `m_file_missing_language`'s grammar first; `rehighlight_editor` re-detects a
  `.m` tab when the newly registered language is what the sniff now picks.
- `crates/fastedit/src/grammar_registry.rs` `TIE_WINNERS` settles the
  catalog tie (objc over matlab). Not needed for `.pp` (Pascal is already the
  lower name, and the gate below keeps Puppet out of ties): don't touch it.
- Tests: `crates/fe-syntax/tests/m_file_sniff.rs`,
  `m_file_missing_grammar.rs`, `m_file_sniff_lexing.rs` (JSON fixture
  registered as stand-ins), and
  `crates/fe-workbench/src/tests/file_associations_redetect/grammar_prompt_m_file.rs`.
  All must still pass unchanged: `.m` behaviour doesn't change.
- `crates/fe-syntax/src/language.rs` holds no `.m` logic
  (`language_name_for_path` gives the first registered claimant); it's not in
  this card's scope.

### What to build

- `sniff.rs`: `language_name_for_pp_file(text_start) -> Option<&'static str>`,
  `"puppet"`, `"pascal"` or `None`, over the same `SNIFF_BYTES`. A line counts
  by its start, past indent and a BOM; text inside a block comment (`/* */`,
  `(* *)`, a `{ }` that isn't `{$`) doesn't count. The first line with a
  strong signal decides; with none, weak signals of one side only decide;
  else `None`. Matching is ASCII-case-insensitive for Pascal, exact for
  Puppet.
  - Puppet, strong: `class <name>` (name of letters, digits, `_`, `::`) then
    `{`, `(` or `inherits`, where `<name>` isn't `function`, `procedure`,
    `constructor`, `destructor`, `operator`, `property`, `var`, `helper`,
    `abstract`, `sealed` or `of` (Pascal's `class function`, `class(TObject)`);
    `define <name>` then `(` or `{`; `node` then a quoted name, `default` or a
    `/regex/`, then `{` or `inherits`; `$name =` (`$` then a lowercase letter
    or `::`, an identifier, `=` not followed by `=`, `>` or `~`); an attribute
    line `<word> =>` (Pascal has no `=>`); a resource `<type> { '<title>':`,
    `"<title>":` or `$var:` (type lowercase, `::` allowed); `include`,
    `require` or `contain` then a class name (letters, `_`, `::`) and no `;`;
    `if $`, `unless `, `case $… {`; `<|` (collector); `function <name>(` on a
    line ending `{` (Puppet 4 functions).
  - Puppet, weak: a `#` comment line (`#` then whitespace, `@`, `=`, `-` or
    end of line; Pascal's `#13`/`#$0D` char codes have a digit or `$`), a
    `/*` comment.
  - Pascal, strong: `program`, `unit`, `library` or `package` then a name and
    `;`; `uses` then names (a `;` on the line or names and `,`);
    `interface` or `implementation` alone; `begin` alone or `begin` + `//`;
    `end.`; `end;` alone; `procedure <name>`; `function <name>` on a line
    ending `;`; `constructor`/`destructor <name>`; `{$…}` directives
    (`{$mode objfpc}`, `{$H+}`, `{$I x}`); `var`, `const` or `type` alone on a
    line; a `:=` outside a string.
  - Pascal, weak: a `//` line, a `(*` comment, a `{ … }` comment (not `{$`).
- `detect.rs`: generalise the `.m` code into one table of sniffed extensions
  (extension, its two languages, the sniff fn, the unsure rule), without
  changing `.m`'s behaviour or `m_file_missing_language`'s signature:
  `("m", ["objc", "matlab"])`, unsure → `objc` if loaded, else the path's; and
  `("pp", ["pascal", "puppet"])`, unsure → `pascal` if loaded, else **no
  language from the path** (detection carries on to shebang, first line and
  content, as for a `.pp` file today). Puppet takes a `.pp` file only on a
  Puppet signal. The missing-language rule is the same for both: the sniff
  surely says a language that isn't loaded → no language (plain), and that
  grammar is offered. Make `.PP` etc. work (ASCII case), and leave a file a
  compound extension ending in `.pp` is claimed for to its owner, as
  `is_bare_m_file` does. Update the module doc (`detect.rs` lines 1-16 and
  `detect_language`'s doc) to say `.m` and `.pp`.
- Public, appended to `crates/fe-syntax/src/lib.rs`'s `pub use` (shared
  append-only): `sniffed_missing_language(path, text_start)` (both
  extensions; `m_file_missing_language` stays, for `.m`),
  `is_sniffed_path(path)`, and `sniff_refuses(path, language, text_start)`:
  true for a bare `.pp` file when `language` is `puppet` and the sniff doesn't
  say `puppet`.
- `wasm_parity.rs`: add `("pp", ["pascal", "puppet"])` to
  `SNIFFED_EXTENSIONS` and name both sniff fns in its doc. With T2125 not
  landed only `puppet` claims `pp` and nothing changes; once both claim it,
  `every_extension_is_well_formed` accepts the pair whichever lands first.
- `grammar_prompt.rs`: `offer_for` uses `sniffed_missing_language` in place
  of `m_file_missing_language`, and drops an offer `sniff_refuses` (so a
  Pascal-looking or unsure `.pp` file is never offered Puppet, through
  `detect` or `catalog_claim`); `rehighlight_editor` uses `is_sniffed_path`
  in place of its `is_m` check, with its doc to match. Nothing else there.

### Behaviour of a bare `.pp` file (no modeline or association)

| loaded | Puppet-looking | Pascal-looking | unsure |
|---|---|---|---|
| neither | plain; Puppet offered | plain; Pascal offered if released | as today: no path language; Pascal offered if released, never Puppet |
| puppet only | `puppet` | plain; Pascal offered if released | as today: shebang/first line/content, never `puppet` |
| pascal only | plain; Puppet offered | `pascal` | `pascal` |
| both | `puppet` | `pascal` | `pascal` |

Either registration order gives the same answers. The file icon is T2270's
Puppet row for every `.pp` file (icons go by name only); nothing to do here.

### Tests (new files)

- `crates/fe-syntax/tests/pp_file_sniff.rs`, set up as `m_file_sniff.rs` and
  `m_file_missing_grammar.rs` are (one lock, the JSON fixture registered as
  `puppet` and/or `pascal` claiming `pp`, withdrawn between tests):
  `PUPPET`, `PASCAL` and `UNSURE` case lists (each signal above at least
  once, plus traps: Pascal `class function`, `TFoo = class(TObject)`,
  `#13#10` char codes, `{$mode objfpc}`, a Puppet `function f(String $x) >>
  String {`, a `# @summary` header, a long `{ }` licence block that leaves
  it unsure, text inside block comments), every row and column of the table
  above in both registration orders (missing-language cases through
  `sniffed_missing_language`), `x.PP`, a modeline and an association still
  winning, a third claimant of `pp` keeping its path claim, and
  `extensions/grammars/puppet/test/sample.pp` read at run time sniffing as
  `puppet`.
- `crates/fe-workbench/src/tests/grammar_prompt_pp_file.rs`, declared by an
  appended `mod` line in `crates/fe-workbench/src/tests/mod.rs` (shared
  append-only), modelled on `grammar_prompt_m_file.rs` (copy its helpers; don't
  reach into `file_associations_redetect`'s): with `puppet` and `pascal` in the
  catalog claiming `pp` and nothing installed, a Puppet-looking `a.pp` is
  offered Puppet, a Pascal-looking one Pascal, an unsure one never Puppet;
  with only Puppet in the catalog, a Pascal-looking or unsure `a.pp` is offered
  nothing; once the offered Puppet registers, the open Puppet-looking tab is
  drawn as `puppet` and an open Pascal-looking one isn't.

## This language

- Grammar: https://github.com/tree-sitter-grammars/tree-sitter-puppet,
  directory `src` (the one nvim-treesitter uses). Pin
  `15f192929b7d317f5914de2b4accd37b349182a6` (HEAD, 2024-12-22; version
  1.3.0 in `tree-sitter.json`). Export `tree_sitter_puppet`, so
  `grammar = "puppet"`, `wasm = "tree-sitter-puppet.wasm"`. ABI 14. No
  scanner. `parser.c` is about 650 KB.
- Licence: MIT (`LICENSE`, Amaan Qureshi); copy it verbatim.
- File extensions: `pp`. File names: none (`Puppetfile` is Ruby). Shebangs:
  none. Sample: `test/sample.pp`. Embedded Puppet templates (`.epp`) are out
  of scope.
- Comments: `line_comment = "#"`, `block_comment = ["/*", "*/"]`.
- `parity_needs`: none.
- Queries: adapt upstream's `queries/highlights.scm` at the pin (MIT, same
  repository). `injections.scm`: upstream's only pattern injects `regex`
  with `#offset!`, which fe-syntax doesn't support: drop it and leave a
  comment-only file. Nvim style if upstream's query is (check its pattern
  order), else tree-sitter style.

## The sample (`test/sample.pp`)

`class profile::web ( String $port = '80', Optional[Integer] $workers = undef ) inherits profile::base { … }`,
`define` types, `node 'web01.example.com' { … }` and a regex node name,
resources with titles, attributes and `=>`, resource defaults and
references (`File['/etc/x']`), `->`/`~>` chaining, collectors (`<| |>`),
`include`/`require`/`contain`, `if`/`elsif`/`else`, `unless`, `case` with a
default, selectors (`$x ? { 'a' => 1, default => 2 }`), `$facts['os']['family']`,
string interpolation `"${var}"` and single-quoted strings, a heredoc
(`@("EOT")`), arrays and hashes, function calls (`lookup()`, `notice()`),
lambdas (`$list.each |$item| { … }`), data types, `#` and `/* */` comments.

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
- `extension.toml`: `id = "tenmoku.grammar_puppet"`, `name = "Puppet syntax"`,
  `version` = upstream's `tree-sitter.json`/`package.json` version (else
  `0.0.1`), `license` = the grammar's SPDX id, `[engine] tenmoku = "1.0"`, one
  `[[contributes.grammars]]` with `language = "puppet"`, the extensions, file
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
- `test/sample.pp`: 40-150 lines of idiomatic code you write yourself, touching
  every construct in "The sample" above; the tree must parse with no `ERROR`
  or `MISSING` node. Generate `test/sample.pp.golden` with
  `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh puppet`, then read it: every
  token class the sample list names is coloured and nothing is obviously
  wrong.
- Attribution: append one row for `puppet` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table, giving the source as `grammar-source.toml`
  does and the licence, and naming in that licence cell every adapted query
  source with its commit and licence (as the astro, svelte and hlsl rows do).
  Add nothing to "Code copied or adapted into this repository" (settled on
  T1463), and don't touch NOTICE. Append only. `THIRD_PARTY.md` is in
  `regatta.toml`'s `shared_append_only`, which is why it isn't in scope.
- File icon: the icon rows for this language's extensions and file names
  land ahead of it in the batch's icon card (T2270, which this card depends
  on), as T2263 mapped Pascal and pip requirements ahead. Don't edit
  `kiln/crates/kiln-ui/src/file_icons_tinted.rs` here; if T2263's guard
  `tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon`
  (fe-workbench) fails for this language, block with its message.
- Change nothing outside this card's scope, that appended row and the
  appended `lib.rs` and `src/tests/mod.rs` lines. If the
  module won't load (ABI, the table validator in
  `vendor/tree-sitter/src/wasm_store.c`, a libc import the wasm stdlib lacks —
  `vendor/tree-sitter/src/wasm-stdlib/imports.txt` lists what it has — over
  `MAX_GRAMMAR_BYTES` = 16 MiB, the load deadline), or a built-in or a
  directory other than `pascal` already claims an extension, block the card
  with the exact error: fixing fe-syntax's loader, the vendored tree-sitter or
  the build script is out of scope (the `.pp` sniff above is in scope). (Memory: c-sharp once tripped the validator's supertype check; the
  build passing is the test.) Writing a grammar from scratch is not this
  card's job either.

## Checks

```sh
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh puppet   # then read the golden
scripts/build-grammar-wasm.sh puppet
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fe-syntax --test pp_file_sniff
cargo nextest run -p fe-syntax   # m_file_* unchanged and passing
cargo nextest run -p fe-workbench grammar_prompt   # pp and m prompt tests
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

## Implementation notes

- **Reused / extended.** The `.m` sniff machinery in
  `crates/fe-syntax/src/detect.rs` became one table, `SNIFFED` (extension,
  two languages, sniff fn, `Unsure` rule), which `detect_language_associated`,
  `m_file_missing_language` (signature unchanged), `sniffed_missing_language`,
  `is_sniffed_path` and `sniff_refuses` all read; `is_bare_m_file` and
  `m_file_language` folded into it. `language_name_for_pp_file` reuses
  `sniff.rs`'s `head`, `leading_word` and `SNIFF_BYTES`. `offer_for` filters
  refused entries out of its `released` iterator, so `detect` and
  `catalog_claim` both skip them (an unsure `.pp` file gets Pascal even when
  Puppet is first in the catalog).
- **Copies to share later (outside this card's scope).**
  - `crates/fe-syntax/tests/pp_file_sniff.rs` `lock`, `manifest_dir` and
    `registered` copy the JSON stand-in helpers that already exist in
    `tests/m_file_sniff.rs:111,118`, `tests/m_file_missing_grammar.rs:22,27,43`,
    `tests/m_file_sniff_lexing.rs:79,84` and `tests/file_mappings.rs:17,28`.
    They belong in one fe-syntax test support module.
  - `crates/fe-workbench/src/tests/grammar_prompt_pp_file.rs` copies `draw`,
    `open` and `language` from `tests/file_associations_redetect.rs:38,45,59`,
    and `offer`, `spec`, `is_registered`, `offers` (catalog made a parameter),
    `toasts`, `install_button`, `window`, `file`, `settle` and `click_install`
    from `tests/file_associations_redetect/grammar_prompt_m_file.rs:18-204`,
    as this spec directs. A shared grammar-prompt test fixture would serve
    both.
- **Grammar gaps at the pin.** tree-sitter-puppet at `15f1929` has no heredoc
  rule (no scanner; `@("EOT")` parses as `ERROR`), and `node_name` is an
  identifier, a string or `default`, so a `/regex/` node name is an `ERROR`
  too. The sample leaves both out (a two-name node stands in for the regex
  one), so it parses with no `ERROR` or `MISSING` node. `contain` isn't a
  keyword in the grammar either: the sample writes `contain(profile::nginx)`,
  a call. A `/* */` comment straight after an expression lexes as division,
  so the sample's block comment heads the file.
