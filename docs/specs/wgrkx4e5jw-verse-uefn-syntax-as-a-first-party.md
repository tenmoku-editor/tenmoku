---
task_uid: "01m8t7y3mee5apwdwgrkx4e5jw"
task: "T506"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "scripts/build-grammar-wasm.sh verse passes, including wasm_parity every_extension_highlights_its_sample for verse"
    required: true
    manual: false
  - id: "C2"
    text: "cargo nextest run -p fe-syntax --test wasm_parity passes (every_extension_is_well_formed)"
    required: true
    manual: false
  - id: "C3"
    text: "test/sample.verse covers every construct in the spec sample list (using and module; class, struct, interface, enum; \u003csuspends\u003e/\u003cdecides\u003e/\u003ctransacts\u003e functions; failable [] calls; if/for/loop/block/case; spawn/race/sync/rush/branch; := and set; {} interpolation; @editable; indented and braced block forms) and parses with no ERROR or MISSING node"
    required: true
    manual: false
  - id: "C4"
    text: "The golden colours a # line comment, a nested \u003c# \u003c# #\u003e #\u003e block comment and a \u003c#\u003e indented comment as comment and the code after each as code (or, on the taku25 fallback, the close-out states the \u003c#\u003e gap)"
    required: true
    manual: false
  - id: "C5"
    text: "grammar-source.toml pins PedroSansM/nvim-verse.nvim (src tree-sitter-verse/src) or the stated fallback by full commit with its LICENSE verbatim; extension.toml claims verse with line_comment \"#\" and block_comment [\"\u003c#\", \"#\u003e\"]"
    required: true
    manual: false
  - id: "C6"
    text: "THIRD_PARTY.md has one appended verse row crediting the grammar and the adapted highlights.scm with commit and licence; nothing is copied from Epic UnrealEngine source, its VS Code extension or its docs pages"
    required: true
    manual: false
---

# Verse (UEFN) syntax as a first-party WebAssembly grammar (extensions/grammars/verse) (Mac T2264)

# Verse (UEFN) syntax as a first-party WebAssembly grammar

User request, low priority. One new directory, `extensions/grammars/verse/`,
following `extensions/grammars/README.md` and the existing grammars
(`extensions/grammars/gdscript/` and `extensions/grammars/lean/` are the
nearest: an indentation-sensitive language whose grammar has a C external
scanner). Verse is Epic Games' language for Unreal Editor for Fortnite
(`.verse` files). This card gives it highlighting and comment tokens. Its
language server is out of scope: Epic's verse-lsp ships only inside Epic's
VS Code extension. Indent on Enter is the follow-up card (it needs
wasm-grammar indents support that doesn't exist yet). Until then a `.verse`
file keeps the previous row's indentation, as every wasm language does.

## This language

- Grammar: vendor it, don't write one. Use
  https://github.com/PedroSansM/nvim-verse.nvim, directory
  `tree-sitter-verse/src`. That repository is a Neovim plugin with the grammar in a
  subdirectory, which the git form handles: `src = "tree-sitter-verse/src"`.
  Pin `0f569db0c7dce661f249b5c5513664a696c0d94a` (HEAD, 2026-10-20; the
  generated `src/parser.c` and `src/grammar.json` were last regenerated at
  5410f72 and match `grammar.js`'s 61 rules). Export `tree_sitter_verse`
  (check in `parser.c`), so `grammar = "verse"` and
  `wasm = "tree-sitter-verse.wasm"`. Ignore the stale `tree-sitter-verse/parser.c`
  at the subdirectory's root.
- Why this one: it is the only candidate whose scanner handles all three
  comment forms: `#` line comments, nested `<# … #>` block comments, and the
  `<#>` indented comment (a `<#>` line followed by indented lines). Its corpus
  tests all three. It also has the most recent activity (88 commits).
  The other candidates, vetted 2026-12-01:
  - Unoqwy/tree-sitter-verse (`d112fbec2676c3be5b8e22f8f92b1c4b4c66223c`, MIT,
    1.0.0 rewrite, a good corpus). Its `block_comment` is a regex token that
    doesn't nest, and its `<#>` comment takes one line only. A patch can't fix
    either, because both live in `grammar.js` and would need a regenerated
    `parser.c`.
  - taku25/tree-sitter-verse (`6b5433e37b52c03c4c07f9468bf7cc11e45f2f82`, MIT,
    7 commits, April 2026). It nests block comments but treats `<#>` as a
    one-line comment. This is the fallback (see the stop condition).
  - MattAMonroe/tree-sitter-verse has no licence and no generated `parser.c`.
    verse-lang/tree-sitter-verse (2018) is an unrelated, empty project.
- Licence: MIT (`LICENSE` at the repository root, "Copyright (c) 2025
  PedroSansM"); copy it verbatim. External scanner: `src/scanner.c`, plain C,
  about 17 KB. It includes `tree_sitter/alloc.h` and `array.h` and uses
  `calloc`, `free` and `iswalnum`. It also includes `stdio.h`, `ctype.h` and
  `wctype.h`. Confirm the module loads: a libc import the wasm stdlib lacks
  means stop (see below).
- Size: `src/parser.c` is about 7 MB, so expect a wasm of a few MB, well
  under `MAX_GRAMMAR_BYTES` (16 MiB). Check the load deadline anyway.
- File extensions: `verse`. File names: none. Shebangs: none. Sample:
  `test/sample.verse`. No built-in claims `verse`.
  `crates/fe-syntax/src/language.rs` has no `verse` row, so there is
  nothing to change there.
- Comments: `line_comment = "#"`, `block_comment = ["<#", "#>"]`.
- `parity_needs`: none.
- Queries: adapt upstream's `tree-sitter-verse/queries/highlights.scm` at the
  pin. It is MIT, from the same repository, so no extra licence file is
  needed. It is nvim style (`earlier_patterns_win = false`). Drop its
  `#set! priority` and `#offset!` patterns, and drop or rename `@spell` and
  other captures fe-syntax has no name for. The grammar is uniform:
  `if`, `for`, `class`, `spawn` and similar keywords are `macro_call`s whose
  `macro:` is an `(identifier)`. Keywords and specifiers are therefore told
  apart by `#match?`/`#eq?` on the identifier, which fe-syntax supports.
  Keep those patterns working. `injections.scm`: comment-only.

## Syntax source and what not to copy

- Read Epic's public docs for the syntax:
  https://dev.epicgames.com/documentation/uefn/verse-language-reference and
  the quick reference
  (https://dev.epicgames.com/documentation/en-us/uefn/verse-language-quick-reference).
  Also read the open Verse book, https://github.com/verselang/book (CC0-1.0),
  whose `docs/VerseSyntaxValidation.md` is a syntax-highlighting test sheet.
  Short snippets from the CC0 book may go into the sample, with a comment
  saying so. Write the rest of the sample yourself, and don't paste blocks
  from Epic's docs site.
- Don't read or copy Epic's own parser or grammar in the UnrealEngine
  repository (`VerseGrammar.h` and friends). It is under Epic's EULA, not an
  open licence. Don't copy from Epic's VS Code extension or verse-lsp either.
  The community EBNF on the Unreal forums (thread 1896217, "v33", June 2024)
  has no stated licence: use it, if at all, only to check your understanding.
  Don't copy from it.
- Don't copy Helix or Zed queries (MPL-2.0 or mixed licences).

## Vetting and stop condition

Vet in this order.

1. Build and load. If the module doesn't load (ABI, table validator, a missing
   libc import, size, load deadline), stop and block with the exact error.
2. Parse the sample. Any ERROR or MISSING node means: don't hand-patch the
   grammar, and don't drop the construct from the sample. Instead, build
   taku25/tree-sitter-verse at the pin above (`src`, MIT). If it parses the
   sample cleanly except for the `<#>` indented comment, switch to it and say
   so in the close-out (`<#>` then highlights as a one-line comment, a stated
   gap). If neither parses the sample, block. Name the failing lines and node
   for each candidate.

Writing a grammar from scratch is not this card's job. It would need a new
`tenmoku-editor/tree-sitter-verse` repository, which is how the Nim fork is
hosted.

## The sample (`test/sample.verse`, 80-150 lines)

Write idiomatic UEFN-style Verse covering all of these:

- `using { /Fortnite.com/Devices }`, `using { /Verse.org/Simulation }`, and
  a nested module (`my_module<public> := module:`).
- `class` (with `<concrete>` and a parent, as `creative_device`), `struct`,
  `interface`, and `enum`, both braced (`enum{ A, B }`) and indented.
- Functions with effect specifiers: `<suspends>`, `<decides>`, `<transacts>`
  and `<override>`. Include access specifiers `<public>` and `<private>`,
  parameters with types, return types, and a `<decides>` function called
  with `[]`.
- Failable expressions: `if (X := Arr[0]):`, `Map[Key]`, `?` on an option,
  `option{…}`, `false?`.
- Control flow: `if`/`else if`/`else`, `for (I := 0..9):`,
  `for (Item : Items, Item > 0)`, `loop:` with `break`, `block:`, and `case`.
- Concurrency: `spawn{ … }`, `race:`, `sync:`, `rush:`, `branch:`.
- `:=` definitions, `var X:int = 0` and `set X += 1`. Include an
  array, a map literal, and a tuple.
- Strings with escapes and `{}` interpolation (`"Score: {Score}"`), and a
  char literal.
- Comments: a `#` line comment, an inline `<# … #>`, a block comment over
  several lines that nests another (`<# outer <# inner #> still outer #>`),
  and a `<#>` indented comment with two indented lines, followed by code that
  is not part of it.
- Attributes: `@editable` on a field, and another attribute if the grammar
  has one (`@doc` or similar).
- Both block forms: an indented `name:` block and the same construct with
  braces (`if (X?) { … }`), plus a dot single-expression form if the grammar
  parses it.

Generate `test/sample.verse.golden` with
`UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh verse` and read it.
Keywords (`if`, `for`, `class`, `spawn`…), specifiers, types, function
names, strings, interpolation braces, numbers and all three comment forms
must each be coloured. Code after the `<#>` comment and after a nested block
comment's last `#>` must be coloured as code.

## Requirements

- `grammar-source.toml` in the git form (`git`, `rev` as the full 40-hex
  commit, `src = "tree-sitter-verse/src"`, `grammar = "verse"`), with a
  comment line saying the grammar lives in a subdirectory of a Neovim plugin
  repository.
- `LICENSE` copied verbatim from the repository root at the pin.
- `extension.toml`: `id = "tenmoku.grammar_verse"`, `name = "Verse syntax"`,
  `version` = upstream's `tree-sitter.json` version (`0.1.0`),
  `license = "MIT"`. One `[[contributes.grammars]]` with
  `language = "verse"`, `extensions = ["verse"]`, the comment tokens above,
  and `earlier_patterns_win = false`. No `packs` and no other new keys.
- `highlights.scm`: self-contained, with captures in fe-syntax's vocabulary
  (`crates/fe-syntax/src/highlight.rs` NAMES/ALIASES). Drop patterns that
  use unsupported predicates (`#offset!`, `#gsub!`, `#has-ancestor?`,
  `#set! priority`, `#lua-match?` unless rewritten as `#match?`) rather than
  leaving them inert. The header gives the source, the commit, the licence,
  and what changed (`extensions/grammars/astro/` is the model).
- `injections.scm`: comment-only. No locals, folds, indents or outline queries.
- Attribution: append one row for `verse` to `THIRD_PARTY.md`'s "Grammars
  shipped as WebAssembly" table. Give the source as `grammar-source.toml`
  does and the MIT licence. Say that `highlights.scm` is adapted from the
  same repository's `tree-sitter-verse/queries/highlights.scm` at the same
  commit, and credit any CC0 verselang/book snippets in the sample. Append only. Add
  nothing to "Code copied or adapted into this repository", and don't touch
  NOTICE (settled on T1463). `THIRD_PARTY.md` is in `regatta.toml`'s
  `shared_append_only`, which is why it isn't in scope.
- Change nothing outside `extensions/grammars/verse/` and that appended row.
  Fixing fe-syntax, the vendored tree-sitter or the build script is out of
  scope: block with the exact error instead.

## Implementation notes

- Grammar: PedroSansM/nvim-verse.nvim at the pin, `src = "tree-sitter-verse/src"`
  (ABI 15, exports `tree_sitter_verse`). It builds with the stock script and
  loads with no missing imports: `tree-sitter-verse.wasm` is 775 KB.
  A cold `register_language` under `GrammarDeadlines::DEFAULT` (10 s load)
  took 1.2 s in release and 2.3–6.4 s in debug (box load average 50–70),
  measured with a scratch test that isn't committed. The sample
  parses with no ERROR or MISSING node on the first candidate, so the taku25
  fallback wasn't needed, and `<#>` indented comments work (golden lines
  13–15 are one `comment` span; `Greeting` on line 16 is code).
- `highlights.scm`: upstream ranks 117 patterns with `(#set! "priority" N)`
  (200, 201, 250, 300), which fe-syntax doesn't read. Dropping those patterns
  outright would gut the query (most type, attribute and keyword overrides
  are among them), so the `#set!` predicates are removed and the patterns
  moved to the end of the file in ascending priority order, upstream order
  within each. With `earlier_patterns_win = false` a later pattern wins on
  the same node, as a higher priority does in Neovim, so outcomes match
  upstream's. The three `#offset!` patterns (colouring a block's `:` via the
  zero-width `macro:` token) are dropped, and `@spell` is removed. The rest
  of upstream's captures map through fe-syntax's NAMES/ALIASES
  (`keyword.conditional` → `keyword`, `string.special.path` →
  `string.special`, `boolean` → `constant.builtin` and so on).
- Three additions at the end of the query, each fixing an upstream pattern
  that a later, more general pattern shadows (in Neovim too): interpolation
  braces as `punctuation.special` (otherwise plain brackets), enum members as
  `constant` (otherwise `variable`), and the collection in
  `for (Item : Items, …)` as `variable` (upstream only handles it inside the
  indented `for:` block, and otherwise colours it `type`).
- Known upstream behaviour kept: the grammar parses `Arr[0]` and `F[]` alike
  as failable calls, so an indexed name is coloured `function`; declaration
  and parameter names are `constant`, as upstream colours every declared
  name.
- Sample: written for this card. No verselang/book snippets were used, so
  the THIRD_PARTY row credits none. Nothing was read from Epic's
  UnrealEngine source, VS Code extension or verse-lsp. The sample uses
  `@editable` and `@editable_number(int):` (with an indented body) as its
  two attributes.
- Attribution: the THIRD_PARTY.md WebAssembly row names the grammar and the
  adapted query (same repository, commit and licence); nothing was added
  to "Code copied or adapted" or NOTICE, as the spec says.
- Reused: `scripts/build-grammar-wasm.sh` and `wasm_parity.rs` unchanged;
  directory layout and headers follow `gdscript/` and `astro/`.
