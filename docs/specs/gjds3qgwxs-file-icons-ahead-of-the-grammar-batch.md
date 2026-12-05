---
task_uid: "01m8taxjx4s10gfjgjds3qgwxs"
task: "T2270"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "kiln-ui test tests::batch_grammar_icons::batch_grammar_names_get_their_glyph_and_tint passes: x.pug, x.jade, _helpers.tpl, x.tpl, site.pp, x.tcl, x.tm, x.tk, x.jsonnet, x.libsonnet, ssh_config and x.mm each get the spec table's glyph and tint (never File/FileCode, never file_icon.default), and x.pas keeps Pascal's glyph"
    required: true
    manual: false
  - id: "C2"
    text: "pp is re-pointed from Pascal's calculator (T2263 table E) to Puppet's row; no SVG, Icon variant or tint token is added (git diff shows only the scoped files; tinted_grammar_icons.rs only drops \"pp\" from the pascal row)"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p kiln-ui passes, including T2263's tinted_grammar_icons tests (specific_marks_are_unique among them), and cargo nextest run -p fe-workbench grammar_file_icons passes"
    required: true
    manual: false
---

# File icons ahead of the grammar batch: Pug, Helm, Puppet, Tcl, Jsonnet, SSH config and Objective-C++ (.mm) rows in the tenmoku icon set

# File icons ahead of the grammar batch: Pug, Helm, Puppet, Tcl, Jsonnet, SSH config and Objective-C++ (.mm)

T2263 made every extension and file name a first-party grammar claims need a
tinted icon (`kiln/crates/kiln-ui/src/file_icons_tinted.rs`), guarded by
fe-workbench's `tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon`,
and mapped the open Pascal and pip cards ahead of their grammars (its table
E). This card does the same for the user-requested grammar batch, so each
grammar card lands with its icon already there and the grammar cards don't
all edit this one file. Rows for names no grammar claims yet are harmless:
icons are chosen by file name alone.

Use only glyphs that are bundled once T2263 has landed (its families and
existing marks). Add no SVG, no `Icon` variant and no tint token. The worker
may pick a closer already-bundled glyph; record any change in
`docs/decisions/<lane>-*.md`.

## Rows

Each extension gets an `ICON_EXTENSIONS` row (glyph) and an `EXTENSIONS` row
(tint); each file name an `ICON_NAMES` and a `FILE_NAMES` row. Keep each row
in its table's matching section with a comment naming the language.

| Language (card) | Extensions / file names | Glyph | Tint | Family / note |
| --- | --- | --- | --- | --- |
| pug | `pug`, `jade` | `braces` (`Icon::Braces`) | web | Template family |
| helm | file name `_helpers.tpl`; extension `tpl` | `braces` | web | Template family; chart `templates/*.yaml` keep YAML's icon |
| puppet | `pp` | `sliders-horizontal` | config | Config family (INI's, CUE's). T2263 table E maps `pp` to Pascal's `calculator`: re-point it to Puppet's row, since the Puppet card takes `.pp` from Pascal; Pascal keeps `pas`, `dpr`, `dpk`, `lpr` |
| tcl | `tcl`, `tm`, `tk` | `file-terminal` | script | Shell family (Awk's) |
| jsonnet | `jsonnet`, `libsonnet` | `sliders-horizontal` | config | Config family |
| ssh_config | file name `ssh_config` | `file-key` (`Icon::FileKey`, bundled) | config | `~/.ssh/config` is named `config` and keeps no icon, as today |
| objc (.mm) | `mm` | `apple` (T2263's) | code | Objective-C's glyph |

Less (`less`), OCaml interface (`mli`) and JSON Lines (`jsonl`, `ndjson`)
have rows already; XSLT's `xsl`/`xslt` already resolve through the XML rows.
Check each before adding and leave existing rows alone.

## Tests (new file)

`kiln/crates/kiln-ui/src/tests/batch_grammar_icons.rs`, declared in
`kiln/crates/kiln-ui/src/tests/mod.rs`:
`batch_grammar_names_get_their_glyph_and_tint` runs `TintedIcons` over every
name in the table (`x.pug`, `x.jade`, `_helpers.tpl`, `x.tpl`, `site.pp`,
`x.tcl`, `x.tm`, `x.tk`, `x.jsonnet`, `x.libsonnet`, `ssh_config`, `x.mm`)
and checks the glyph and the tint, never `File`/`FileCode` and never
`file_icon.default`, and that `x.pas` keeps Pascal's glyph.

T2263's `specific_marks_are_unique` must still pass (the table uses family
glyphs, and `file-key` is no language's own mark; if it is by then, pick
another bundled glyph).

## Checks

```sh
cargo nextest run -p kiln-ui
cargo nextest run -p fe-workbench grammar_file_icons
cargo clippy -p kiln-ui --all-targets -- -D warnings   # kiln is its own workspace: pass -p or --workspace
```

## Implementation notes

- Reused the bundled glyphs and tints in `TintedIcons`' tables; no new SVG,
  `Icon` variant or token.
- The first pass blocked: `tests/tinted_grammar_icons.rs` listed `pp` under
  Pascal, against C1/C2. The lead's respec (revision 2) added that file to
  scope; its only change drops `"pp"` from the pascal row (rustfmt may reflow
  it). `.pp` is covered by `tests/batch_grammar_icons.rs`.
