---
task_uid: "01m8taxkryj6tpvcgn0bwk13b1"
task: "T2271"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-syntax test file_mappings passes: json_lines_files_are_json (a.jsonl, A.NDJSON are json; three JSON lines parse with no ERROR; fences jsonl, ndjson, jsonlines are json), mm_files_are_objc_once_registered, and path_rules_reach_registered_languages (templates/*.yaml, *.yml, *.tpl are helm and .ssh/config and ssh_config.d/*.conf are ssh_config only while registered; values.yaml, templates/nested/x.yaml stay yaml; .git/config stays gitconfig)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/build-grammar-wasm.sh ocaml_interface objc passes (test/sample.mli parses with no ERROR or MISSING node and matches its read golden; objc's golden is unchanged), and cargo nextest run -p fe-syntax --test wasm_parity passes"
    required: true
    manual: false
  - id: "C3"
    text: "ocaml_interface pins tree-sitter/tree-sitter-ocaml a1c562e73ab787dcc69fdc2e5510c53bbce5364f, src grammars/interface/src, grammar ocaml_interface, extensions [mli], packs [functional]; its highlights.scm is OCaml's upstream query with only the header changed (or the dropped patterns listed); THIRD_PARTY.md has one appended ocaml_interface row"
    required: true
    manual: false
  - id: "C4"
    text: "objc's extension.toml claims mm with a comment on what Objective-C++ constructs stay plain; cargo nextest run -p fe-syntax, cargo nextest run -p fastedit grammar_install and cargo nextest run -p fe-workbench grammar_file_icons pass"
    required: true
    manual: false
---

# File mappings onto grammars we ship: .jsonl/.ndjson as JSON, .mm as Objective-C, .mli as OCaml interface (extensions/grammars/ocaml_interface), and path rules for Helm chart templates and ~/.ssh/config

# File mappings onto grammars we ship: .jsonl/.ndjson as JSON, .mm as Objective-C, .mli as OCaml interface, and path rules for Helm templates and ~/.ssh/config

User request (grammar gap study, 2026-12-01): "file the mappings". Four small
changes that give files to grammars we already have, plus the two path rules
the Helm and SSH config cards of this batch need (a manifest can only claim
extensions and whole file names).

## 1. JSON Lines: `.jsonl`, `.ndjson` -> `json`

- House pattern: JSONC is not its own language id; it is an extension of the
  built-in `json` Def plus a fence alias (`crates/fe-syntax/src/language.rs`,
  `extensions` of the `json` Def and `ALIASES` `("jsonc", "json")`). Do the
  same: add `jsonl` and `ndjson` to the `json` Def's `extensions`, and
  `("jsonl", "json")`, `("ndjson", "json")` and `("jsonlines", "json")` to
  `ALIASES` (Markdown fence names; linguist and VS Code call it
  `jsonl`/`JSON Lines`).
- It parses: tree-sitter-json 0.24.8 (Cargo.lock) has
  `document: $ => repeat($._value)`, so one value per line is a document of
  many values with no `ERROR`. No built-in JSON language server exists, so
  nothing reports "End of file expected".
- Icons exist already (`file_icons_tinted.rs`: `jsonl`, `ndjson` ->
  `FileBraces`, data tint).

## 2. `.mm` -> `objc`

- Add `"mm"` to `extensions/grammars/objc/extension.toml`'s `extensions`,
  with a comment: tree-sitter-objc (pinned
  `181a81b8f23a2d593e7ab4259981f50122909fda`) is Objective-C over
  tree-sitter-c, not C++, so in an Objective-C++ file the Objective-C and C
  parts highlight and C++-only constructs (namespaces, templates, `::`
  qualified names, `class`, references, lambdas) parse as errors and stay
  plain or partly coloured. There is no permissive Objective-C++ tree-sitter
  grammar (nvim-treesitter has none; VS Code's is TextMate), and the C++
  grammar can't parse `@interface`/`[obj msg]`, so `objc` is the better owner.
  Say that in the close-out.
- `.mm` isn't sniffed (`crates/fe-syntax/src/sniff.rs` handles `.m` only;
  `tests/m_file_sniff.rs` `no_other_extension_is_sniffed` already registers
  objc with `mm`). Nothing else claims `mm`.
- The `.mm` icon row (objc's `apple`, code tint) lands in this batch's icon
  card, which this card depends on (T2263's guard
  `every_grammar_manifest_extension_and_file_name_has_an_icon` checks every
  manifest extension).
- objc's sample and golden don't change.

## 3. `.mli` -> a new `ocaml_interface` directory

- Our OCaml (`extensions/grammars/ocaml/`) compiles only the implementation
  grammar (`src = "grammars/ocaml/src"`, `.ml`); its THIRD_PARTY row says
  "not `ocaml_interface` or `ocaml_type`". Upstream has the interface grammar
  at the same pin: tree-sitter/tree-sitter-ocaml
  `a1c562e73ab787dcc69fdc2e5510c53bbce5364f`,
  `grammars/interface/src` (`parser.c` exports `tree_sitter_ocaml_interface`,
  ABI 15, 20.8 MB, smaller than the implementation's 24.3 MB, which builds
  under `MAX_GRAMMAR_BYTES`; `scanner.c` includes
  `../../../common/scanner.h`, so the whole commit is fetched, as for OCaml).
  `tree-sitter.json` lists it for `mli`.
- Add `extensions/grammars/ocaml_interface/`:
  - `grammar-source.toml`: OCaml's `git` and `rev`,
    `src = "grammars/interface/src"`, `grammar = "ocaml_interface"`, with
    OCaml's comment lines adapted. A different export, so no shared module;
    if `wasm_parity` objects to the shared commit with a different `src`,
    block with its message.
  - `extension.toml`: `id = "tenmoku.grammar_ocaml_interface"`,
    `name = "OCaml interface syntax"`, `version = "0.26.0"`,
    `license = "MIT"`, `language = "ocaml_interface"`,
    `wasm = "tree-sitter-ocaml-interface.wasm"`, `extensions = ["mli"]`,
    `packs = ["functional"]` (OCaml's: the pack offers both together),
    `earlier_patterns_win = false`, `block_comment = ["(*", "*)"]`, no
    shebangs.
  - `highlights.scm`: upstream's single `queries/highlights.scm` serves both
    grammars: copy OCaml's file and change only its header (say it is the
    same upstream query OCaml uses). Check every node it names exists in the
    interface grammar's `node-types.json`; drop any that don't, and say so.
  - `injections.scm`: as OCaml's.
  - `LICENSE`: OCaml's (MIT), verbatim.
  - `test/sample.mli`: 40-100 lines of an interface: `val` with labelled,
    optional and polymorphic types, abstract and variant and record `type`s,
    `module type S = sig … end`, functor signatures, `include`, `open`,
    `exception`, `external`, a GADT, a polymorphic variant, `[@@deriving]`
    and `[@@ocaml.doc]` attributes, `(** doc *)` and `(* *)` comments. No
    `ERROR` or `MISSING` node; generate and read the golden.
- `.mli` icon exists already (`mli` -> `LetterO`, code tint).
- Append one THIRD_PARTY.md "Grammars shipped as WebAssembly" row for
  `ocaml_interface` (source, `grammars/interface/src`, MIT, query = upstream's
  `queries/highlights.scm` at that commit). Append only; leave OCaml's row as
  it is.

## 4. Path rules for registered languages (Helm, SSH config)

`PATH_SUFFIXES` in `crates/fe-syntax/src/language.rs` gives a file a
language by the end of its path (`.git/config` -> `gitconfig`), checked
before file names and extensions, but only for built-in languages
(`listed()`), and only literal tails. Extend it:

- A rule may name a registered (WebAssembly) language: it applies only while
  that language is registered; otherwise the file falls through to its name
  and extension as today (a chart's `templates/deploy.yaml` stays `yaml`
  until Helm is installed). Built-in rules are unchanged.
- A tail's last component may contain `*`, matching any run of characters
  but `/` (ignoring ASCII case, as now). No other glob syntax.
- Rows: `templates/*.yaml`, `templates/*.yml`, `templates/*.tpl` -> `helm`;
  `.ssh/config`, `ssh_config.d/*.conf` -> `ssh_config`. A YAML file in a
  `templates` folder that isn't Helm is harmless as `helm`: Helm's text is
  injected YAML, so it highlights as YAML.
- `files.associations` still wins over path rules, as over everything else.
  Keep the compound-extension and newcomer logic of `owner_for_path`
  consistent (a rule naming the newcomer applies to it). Out of scope:
  re-detecting already-open tabs when Helm registers, and offering a
  language's install by path (the offer stays by extension and file name;
  Helm's manifest claims `_helpers.tpl` for that).
- Doc comments on `PATH_SUFFIXES` and `language_name_for_path` say the new
  rules.

## Tests (new file)

`crates/fe-syntax/tests/file_mappings.rs`, using `register_language` stand-ins
as `tests/m_file_sniff.rs` does (its `registered`/`lock` pattern, the
`tests/fixtures/tree-sitter-json.wasm` fixture), each test unregistering what
it registered:

- `json_lines_files_are_json`: `a.jsonl`, `A.NDJSON` -> `json`; three lines
  of JSON objects parse with no `ERROR`; fence names `jsonl`, `ndjson`,
  `jsonlines` resolve to `json`.
- `mm_files_are_objc_once_registered`: with objc registered from the real
  objc manifest's extensions (read `extensions/grammars/objc/extension.toml`
  at run time from `CARGO_MANIFEST_DIR`), `x.mm` -> `objc`.
- `path_rules_reach_registered_languages`: with `helm` and `ssh_config`
  stand-ins registered (no extensions), `chart/templates/deploy.yaml`,
  `chart/templates/svc.yml`, `chart/templates/_helpers.tpl` -> `helm`,
  `/home/u/.ssh/config` -> `ssh_config`, `/etc/ssh/ssh_config.d/10-x.conf` ->
  `ssh_config`; `chart/values.yaml` and `templates/nested/x.yaml` stay
  `yaml`; `.git/config` still `gitconfig`. With them unregistered,
  `templates/deploy.yaml` -> `yaml` and `.ssh/config` -> `None`.

## Checks

```sh
cargo nextest run -p fe-syntax --test file_mappings
cargo nextest run -p fe-syntax
UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh ocaml_interface   # then read it
scripts/build-grammar-wasm.sh ocaml_interface objc
cargo nextest run -p fe-syntax --test wasm_parity
cargo nextest run -p fastedit grammar_install
cargo nextest run -p fe-workbench grammar_file_icons
```

If the module won't load (validator, ABI, size, deadline), block with the
exact error: fixing the vendored tree-sitter or the build script is out of
scope.

## Implementation notes

- Reused: `PATH_SUFFIXES`/`path_ends_with` (extended with a `*` in a tail's
  last component, `wildcard_match`), `built_in_name` and `runtime::by_name`
  for the language a rule names, and `m_file_sniff.rs`'s `lock`/`registered`
  pattern with `tests/fixtures/tree-sitter-json.wasm` in `file_mappings.rs`.
  The test reads objc's `extensions = [...]` line itself, as fe-syntax has no
  TOML dev-dependency (wasm_parity's checker keeps it a one-line list).
- Path rules are checked in `owner_for_path` before everything else, as
  before; a rule's language counts while it's built in or registered, so a
  registered Helm takes `templates/*.yaml` from `yaml` and from an extension
  newcomer (`extension_would_take` is false there), and an unregistered one
  passes the file on to name and extension. `files.associations` sit above
  `language_name_for_path` in `detect_language_associated`, unchanged.
- Outside the listed scope, by necessity: `crates/fe-syntax/tests/json_file_names.rs`
  asserted `proj/x.jsonl` is `None`, which this spec reverses; the line now
  asserts `json`. THIRD_PARTY.md gets the one appended `ocaml_interface` row
  C3 asks for.
- `.mm` as `objc`: tree-sitter-objc builds on tree-sitter-c, so in
  Objective-C++ the Objective-C and C parts highlight and C++-only
  constructs (namespaces, templates, `::` names, `class`, references,
  lambdas) parse as errors and stay plain or partly coloured. No permissive
  Objective-C++ tree-sitter grammar exists and C++'s can't parse
  `@interface` or `[obj msg]`, so `objc` is the better owner.
- `ocaml_interface`'s highlights.scm is OCaml's upstream query with only the
  header changed; every node and field it names is in
  `grammars/interface/src/node-types.json` (checked by script; the only
  misses were predicate strings), so nothing is dropped. The 4.1 MB module
  builds and highlights the 75-line sample with no ERROR or MISSING node.
  The sample's `external` names a C stub (`"store_length"`) rather than a
  `%` primitive: upstream's query colours `%s` in any string as a format
  conversion, which would have read as a fault in the golden.
