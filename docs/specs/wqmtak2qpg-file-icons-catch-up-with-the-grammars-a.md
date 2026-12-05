---
task_uid: "01m8t78242k7b9zkwqmtak2qpg"
task: "T2263"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-ui tests tests::tinted_grammar_icons::every_supported_language_has_a_tinted_icon, tests::tinted_grammar_icons::family_members_share_their_family_glyph and tests::tinted_grammar_icons::specific_marks_are_unique pass: every extension and file name of the spec's 131 languages (tables A-E) gets its tabled glyph, never File or FileCode, in a tint other than file_icon.default"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench test tests::grammar_file_icons::every_grammar_manifest_extension_and_file_name_has_an_icon passes, reading every extensions/grammars/*/extension.toml at run time (a new grammar directory with no icon row fails it)"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p kiln-ui passes, including tests::icon_stroke::every_bundled_icon_strokes_at_1_75, tests::assets::bundled_files_match_the_enum and tests::tinted_language_icons (only its view.erb and page.heex samples removed)"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fastedit --test notice passes with THIRD_PARTY.md and kiln/THIRD_PARTY.md listing every new SVG (the Tabler count, and a Lucide bullet split ISC/MIT by icons/\u003cname\u003e.json)"
    required: true
    manual: false
  - id: "C5"
    text: "Tabler's LICENSE ships as tabler-icons-LICENSE.txt from scripts/bundle-macos.sh, scripts/package-linux.sh and scripts/package-windows.ps1, and scripts/test-bundle-macos.sh checks it (T1614 F1)"
    required: true
    manual: false
  - id: "C6"
    text: "On the Mac: cargo run -p fe-workbench --example screenshots matches every golden; the new language_icons_dark/light goldens show a tree with one file per new mark and per family; file_icons_* and setup_wizard_* stay byte-identical (git status)"
    required: true
    manual: false
  - id: "C7"
    text: "extensions/grammars/README.md's Adding a language says a new language needs icon rows in file_icons_tinted.rs, and docs/design-language.md's Icons section has current counts and the families"
    required: true
    manual: false
---

# File icons catch up with the grammars: a tinted glyph for all 131 supported languages in the tenmoku set, Tabler marks and Lucide glyphs plus family glyphs (template, Lisp, shader, hardware, low-level, BASIC, diagram), and Tabler's licence shipped

# Catch the tenmoku icon set up with the grammars

User request: "We've added a ton of new file type grammars but our file icons
haven't kept pace. Let's look at expanding those to cover as many of the
languages as we support. Where a specific icon isn't appropriate we could have
a generic one i.e. for templating languages."

Builds on T1614 (a line glyph per language: Lucide plus Tabler marks,
`assets/tabler-icons/`), T1615 (project files and folder roles) and T1517
(the tints). Only `TintedIcons` (`workbench.icon_theme = "tenmoku"`, the
default) changes; `ColouredIcons` (material) and `LucideIcons` (minimal) are
out of scope.

## How icons work today (main @ 8b7bf59b5)

- `kiln/crates/kiln-ui/src/file_icons.rs`: the `icons!` macro takes per-dir
  blocks, `"icons" { Variant => "lucide-name" }` (Lucide 1.52.0, in
  `assets/icons/`) and `"tabler-icons" { … }` (Tabler v3.50.0
  `icons/outline/`, in `assets/tabler-icons/`). Every icon is served at
  `kiln-ui/icons/<name>.svg`, so no name may repeat across sets. Lucide's own
  `FILE_NAMES`/`EXTENSIONS` tables live here.
- `kiln/crates/kiln-ui/src/file_icons_tinted.rs`: `ICON_NAMES` and
  `ICON_EXTENSIONS` (glyph) and `FILE_NAMES` and `EXTENSIONS` (tint token)
  are laid over Lucide's tables. Lookup is by file name only, never by
  language id: exact name (lowercase) first, then `.env*`, then the last two
  extensions (`blade.php`, `component.html`), then the last one, else `file`
  in `file_icon.default`. Lucide's exact names (`Cargo.toml`, `pom.xml`,
  `LICENSE`, …) beat our extensions: keep test samples off them.
- Tints are the existing `file_icon.*` tokens: rust, code, toml, markdown,
  config, data, script, web, image, default. Add no token (a new token group
  breaks `crates/fe-config/tests/design_role_tokens.rs`).
- Every SVG is on a 24 grid at `stroke-width="1.75"` (Lucide and Tabler ship
  2; edit it), enforced by `tests::icon_stroke`. Tabler files also lose their
  leading metadata comment. `tests::assets::bundled_files_match_the_enum`
  checks each dir against the enum.
- Licences: Lucide is ISC, with Feather's MIT for icons whose
  `icons/<name>.json` at the pinned commit lists `colebemis` (check each new
  one); Tabler is MIT. Both THIRD_PARTY.md files list each icon (the Lucide
  "added for …" bullets, the "The 39 SVGs of Tabler Icons" paragraph);
  `crates/fastedit/tests/notice.rs` checks the rows. The marks are their
  owners', used only to identify file types (the paragraph already says so).
- Carried gap (T1614 F1): `assets/tabler-icons/LICENSE` ships in no package.
  `scripts/bundle-macos.sh`, `scripts/package-linux.sh` and
  `scripts/package-windows.ps1` ship Lucide's and Material's licences only.
  This card adds more Tabler marks, so it fixes that too.

## Inventory

131 languages: the 39 listed built-ins in `crates/fe-syntax/src/language.rs`
`DEFS` (hidden ones excluded), plus the 100 first-party wasm grammars in
`extensions/grammars/*/extension.toml` (`php_only` is injection-only and has
no files), less the 8 that are both (cpp, csharp, kotlin, php, ruby, scala,
sql, swift). Checked by running `TintedIcons`' lookup over every extension
and file name each one claims:

- 61 have a glyph and a tint for every file they claim (table D);
- 17 have one, but some of their extensions or file names are blank (B);
- 49 have none at all (A);
- 4 show another language's mark (C).

## Families (generic glyphs)

Where no mark fits, a language takes its family's glyph. Seven families;
two reuse a glyph that's already bundled, and five glyphs are new.

| Family | Glyph | Tint | Languages |
| --- | --- | --- | --- |
| Template | L `braces` (bundled, the outline's) | web | EJS, Handlebars/Mustache, Liquid, Jinja/Nunjucks, Go templates, Razor, ERB, Blade, HEEx |
| Lisp | L `parentheses` (bundled, Racket's) | code | Racket, Scheme, Common Lisp, Emacs Lisp, Clojure |
| Shader/GPU | L `gpu` | code | GLSL, HLSL, WGSL, CUDA |
| Hardware | L `microchip` | code | Verilog/SystemVerilog, VHDL, Devicetree |
| Low-level | L `binary` | code | Assembly, WebAssembly text |
| BASIC | T `letter-b` | code | VBA, VB.NET, VBScript |
| Diagram | L `workflow` | markdown | Mermaid, Graphviz DOT |

Existing glyphs also gain members: shell `file-terminal` (Awk), build
`hammer` (Meson), config `sliders-horizontal` (CUE), IDL `file-box` (WIT, with
Protocol Buffers). Dialects take their parent's glyph, as `.kts` does: Cython
(Python), Luau (Lua), BibTeX (LaTeX). Twig keeps its own `sprout`.

## New SVGs (23)

- Tabler v3.50.0 `icons/outline/` (10): `brand-angular`, `brand-graphql`,
  `brand-prisma`, `brand-azure`, `letter-a`, `letter-b`, `letter-d`,
  `letter-l`, `letter-t`, `letter-w`.
- Lucide 1.52.0 (13): `gpu`, `microchip`, `binary`, `workflow`, `gamepad-2`,
  `apple` (the fruit), `crown`, `radical`, `landmark`, `languages`,
  `shield-check`, `globe`, `calculator`.

The worker may swap a glyph for a closer one from the same two pinned sets.
Record each swap in `docs/decisions/<lane>-*.md`. Don't use any other source:
it would need a new licence.

## Table

L = Lucide, T = Tabler. "Extensions / file names" lists everything the
language claims; every entry needs a row (`ICON_EXTENSIONS` or `ICON_NAMES`
for the glyph, `EXTENSIONS` or `FILE_NAMES` for the tint).

### A. Languages with no icon today (49): every extension and file name draws the blank `file` in `file_icon.default`

| Language | From | Extensions / file names | Proposed glyph | Set | Tint | Note |
| --- | --- | --- | --- | --- | --- | --- |
| ada | wasm | `adb`, `ads`, `ada` | `letter-a` | T | code |  |
| asm | wasm | `asm`, `s`, `nasm`, `masm` | `binary` | L | code | Low-level family |
| awk | wasm | `awk`, `gawk` | `file-terminal` | L | script | Shell family |
| bibtex | wasm | `bib`, `bibtex` | `sigma` | L | markdown | LaTeX's glyph |
| bicep | wasm | `bicep`, `bicepparam` | `brand-azure` | T | config |  |
| clojure | wasm | `clj`, `cljs`, `cljc`, `edn`, `bb` | `parentheses` | L | code | Lisp family |
| cobol | wasm | `cob`, `cbl`, `cobol`, `cpy`, `ccp` | `landmark` | L | code |  |
| commonlisp | wasm | `lisp`, `lsp`, `cl`, `asd`, `asdf`, `ros` | `parentheses` | L | code | Lisp family |
| cuda | wasm | `cu`, `cuh` | `gpu` | L | code | Shader/GPU family |
| cue | wasm | `cue` | `sliders-horizontal` | L | config | Config family (INI's) |
| cython | wasm | `pyx`, `pxd`, `pxi` | `brand-python` | T | script | Python's (dialect) |
| d | wasm | `d`, `di` | `letter-d` | T | code |  |
| devicetree | wasm | `dts`, `dtsi`, `dtso` | `microchip` | L | code | Hardware family |
| dot | wasm | `dot`, `gv` | `workflow` | L | markdown | Diagram family |
| ejs | wasm | `ejs` | `braces` | L | web | Template family |
| elisp | wasm | `el` | `parentheses` | L | code | Lisp family |
| fluent | wasm | `ftl` | `languages` | L | data |  |
| fortran | wasm | `f90`, `f95`, `f03`, `f08` | `radical` | L | code |  |
| gdscript | wasm | `gd` | `gamepad-2` | L | script |  |
| glsl | wasm | `glsl`, `vert`, `frag`, `geom`, `comp`, `tesc`, `tese` | `gpu` | L | code | Shader/GPU family |
| gotmpl | wasm | `gotmpl`, `tmpl` | `braces` | L | web | Template family |
| graphql | wasm | `graphql`, `gql`, `graphqls` | `brand-graphql` | T | data |  |
| handlebars | wasm | `hbs`, `handlebars`, `mustache` | `braces` | L | web | Template family |
| hlsl | wasm | `hlsl`, `hlsli`, `fx`, `fxh` | `gpu` | L | code | Shader/GPU family |
| http | wasm | `http`, `rest` | `globe` | L | web |  |
| jinja | wasm | `jinja`, `jinja2`, `j2`, `njk` | `braces` | L | web | Template family |
| lean | wasm | `lean` | `letter-l` | T | code |  |
| liquid | wasm | `liquid` | `braces` | L | web | Template family |
| luau | wasm | `luau` | `moon` | L | script | Lua's (dialect) |
| matlab | wasm | `m` | (none: `.m` goes to Objective-C) | | | see Open question |
| mermaid | wasm | `mmd`, `mermaid` | `workflow` | L | markdown | Diagram family |
| meson | wasm | `meson.build`, `meson.options`, `meson_options.txt` | `hammer` | L | config | Build family (Make's) |
| nim | wasm | `nim`, `nims`, `nimble` | `crown` | L | code |  |
| objc | wasm | `m` | `apple` | L | code | `.m`, shared with MATLAB |
| prisma | wasm | `prisma` | `brand-prisma` | T | data |  |
| razor | wasm | `cshtml`, `razor` | `braces` | L | web | Template family |
| rego | wasm | `rego` | `shield-check` | L | config |  |
| rst | wasm | `rst` | `file-text` | L | markdown | prose: the text glyph in the Markdown tint |
| scheme | wasm | `scm`, `ss`, `sld` | `parentheses` | L | code | Lisp family |
| typst | wasm | `typ` | `letter-t` | T | markdown |  |
| vba | wasm | `bas`, `frm` | `letter-b` | T | code | BASIC family |
| vbnet | wasm | `vb` | `letter-b` | T | code | BASIC family |
| vbscript | wasm | `vbs`, `vbe` | `letter-b` | T | code | BASIC family |
| verilog | wasm | `v`, `vh`, `sv`, `svh` | `microchip` | L | code | Hardware family |
| vhdl | wasm | `vhd`, `vhdl` | `microchip` | L | code | Hardware family |
| wat | wasm | `wat`, `wast` | `binary` | L | code | Low-level family |
| wgsl | wasm | `wgsl` | `gpu` | L | code | Shader/GPU family |
| wit | wasm | `wit` | `file-box` | L | data | IDL family (Protocol Buffers') |
| wolfram | wasm | `wl`, `wls`, `wlt`, `mt` | `letter-w` | T | script |  |

### B. Languages with an icon whose other extensions or file names are still blank (17): add rows with the language's existing glyph and tint

| Language | From | Blank today | Glyph | Tint |
| --- | --- | --- | --- | --- |
| bash | built-in | `mvnw` | `package (mvnw, as gradlew)` | code |
| erlang | wasm | `escript` | `letter-e` | code |
| gitcommit | built-in | `SQUASH_MSG`, `NOTES_EDITMSG`, `EDIT_DESCRIPTION` | `brand-git` | config |
| gitignore | built-in | `.prettierignore`, `.eslintignore`, `.stylelintignore`, `.vscodeignore`, `.helmignore`, `.gcloudignore`, `.ignore`, `.rgignore`, `.fdignore` | `brand-git` | config |
| groovy | wasm | `gvy`, `gy`, `gsh`, `Jenkinsfile` | `letter-g` | code |
| ini | built-in | `service`, `timer`, `socket`, `mount`, `path`, `target`, `.pypirc`, `.flake8` | `sliders-horizontal` | config |
| json | built-in | `avsc`, `.ember-cli`, `.prettierrc`, `.lintstagedrc`, `.stylelintrc` | `file-braces` | data |
| latex | wasm | `cls` | `sigma` | markdown |
| nginx | wasm | `nginx`, `nginxconf` | `server` | config |
| perl | wasm | `t`, `psgi` | `letter-p` | script |
| r | wasm | `.Rprofile` | `letter-r` | script |
| racket | wasm | `rktl`, `rktd` | `parentheses` | code |
| ruby | built-in + wasm | `jbuilder`, `Vagrantfile`, `Fastfile`, `Dangerfile`, `Appfile`, `Matchfile`, `Pluginfile`, `Berksfile`, `Thorfile`, `Steepfile`, `.irbrc`, `.pryrc` | `gem` | script |
| starlark | wasm | `sky`, `BUILD`, `WORKSPACE`, `Tiltfile` | `star` | config |
| vim | wasm | `vimrc`, `vimrc`, `.exrc` | `letter-v` | script |
| xml | built-in | `csproj`, `vbproj`, `fsproj`, `vcxproj`, `jsproj`, `proj`, `props`, `targets`, `nuspec`, `resx`, `xaml`, `axaml`, `wsdl`, `xliff`, `xlf`, `rss`, `atom`, `kml`, `gpx`, `storyboard`, `xib`, `appxmanifest`, `vsixmanifest`, `pubxml`, `ruleset`, `csl` | code-xml; `package` for csproj, vbproj, fsproj, vcxproj, jsproj, proj, nuspec (code tint, as pom.xml) | data |
| yaml | built-in | `.clang-format`, `.clangd`, `.clang-tidy`, `CITATION.cff`, `.gemrc`, `.yamllint`, `Procfile` | `file-sliders` | config |

### C. Languages that borrow another language's mark today (4): re-point

| Language | Extensions | Proposed glyph | Set | Tint | Note |
| --- | --- | --- | --- | --- | --- |
| angular | `component.html` | `brand-angular` | T | web | was `brand-html5` (HTML's), via `component.html` |
| erb | `erb` | `braces` | L | web | Template family; was `gem` (Ruby's) |
| blade | `blade.php` | `braces` | L | web | Template family; was `brand-php` (PHP's) |
| heex | `heex` | `braces` | L | web | Template family; was `droplet` (Elixir's), code tint |

### D. Covered today, unchanged (61)

astro, batch, c, cmake, cpp, csharp, css, csv, dart, diff, dockerfile, dotenv, elixir, elm, fish, fsharp, gitattributes, gitconfig, gitrebase, gleam, go, gomod, gosum, gowork, haskell, hcl, html, java, javascript, json5, julia, just, kdl, kotlin, lua, make, markdown, nix, nu, ocaml, php, powershell, properties, proto, python, ron, rust, scala, scss, solidity, sql, svelte, swift, terraform, toml, tsv, tsx, twig, typescript, vue, zig.

### E. Map these ahead of grammar cards still open (no grammar yet)

- Pascal/Delphi (T2125): `pas`, `pp`, `dpr`, `dpk`, `lpr` → L `calculator`
  (Pascal's adding machine), code.
- pip requirements (T1902): `requirements-dev.txt`, `requirements_dev.txt`,
  `requirements-test.txt`, `requirements_test.txt`, `dev-requirements.txt`,
  `test-requirements.txt`, `requirements.in`, `requirements-dev.in`,
  `constraints.txt` → L `package`, script, as `requirements.txt` has today.

Then the manifest guard below won't fail those cards if they land after this
one.

## Known limits

- `.m` is claimed by both Objective-C and MATLAB. An icon is chosen by file
  name, not by the grammar that gets installed, so `.m` shows Objective-C's
  `apple` and MATLAB has no glyph of its own.
- Files whose language comes only from a shebang or modeline keep their
  name's icon (an extension-less script stays blank), as today.

## Tests (new files)

- `kiln/crates/kiln-ui/src/tests/tinted_grammar_icons.rs`, declared in
  `src/tests/mod.rs`:
  - `every_supported_language_has_a_tinted_icon` runs over a table of all
    131 languages, each with every extension and file name it claims
    (tables A to D plus E). Each one resolves to its expected glyph, which
    is never `File` or `FileCode`, in a tint that's never
    `file_icon.default`.
  - `family_members_share_their_family_glyph` checks the families above.
  - `specific_marks_are_unique` checks that no glyph used as one language's
    own mark is also another language's or a family's.
- `crates/fe-workbench/src/tests/grammar_file_icons.rs`, declared in
  `src/tests/mod.rs`:
  - `every_grammar_manifest_extension_and_file_name_has_an_icon` reads every
    `extensions/grammars/*/extension.toml` at run time from
    `CARGO_MANIFEST_DIR`, not `env!`. Every `contributes.grammars`
    extension (as `x.<ext>`) and file name must get a glyph that isn't
    `File`, through `fe_ui::TintedIcons`, in a tint that isn't
    `file_icon.default`. This guards the grammars added later.
- `kiln/crates/kiln-ui/src/tests/tinted_language_icons.rs` (T1614's): drop
  `view.erb` from Ruby's samples and `page.heex` from Elixir's, since both
  now take the Template glyph. Change nothing else.

## Screenshot

Add a new scene, `crates/fe-workbench/examples/screenshots/language_icons_scene.rs`,
registered in `main.rs` and `scenes.rs` beside `icons_scene`. It draws a
project tree in dark and light (`language_icons_dark.png`,
`language_icons_light.png`) with one file per new mark and one per family,
e.g. `schema.graphql`, `app.component.html`, `main.bicep`, `page.jinja`,
`view.hbs`, `core.clj`, `shade.wgsl`, `top.sv`, `boot.s`, `macros.bas`,
`flow.mmd`, `app.m`, `doc.typ`, `api.http`, `policy.rego`, `main.f90`. Make
the window tall enough for every row (T1615 found 480 px cut the tree off).
The existing `file_icons_*` and `setup_wizard_*` goldens must stay
byte-identical: check with `git status`, because `UPDATE_SCREENSHOTS`
reports "updated" even for unchanged files.

## Docs and licences

- THIRD_PARTY.md and kiln/THIRD_PARTY.md: the Tabler paragraph's count and
  its kinds (brand marks, letter monograms); a Lucide "added for
  `TintedIcons`' grammar languages" bullet, split ISC/MIT by each
  `icons/<name>.json`.
- Ship `kiln/crates/kiln-ui/assets/tabler-icons/LICENSE` as
  `tabler-icons-LICENSE.txt` from `scripts/bundle-macos.sh`,
  `scripts/package-linux.sh` and `scripts/package-windows.ps1`, and check it
  in `scripts/test-bundle-macos.sh`.
- docs/design-language.md, Icons: correct the counts (it says 32 Tabler
  marks and 120 Lucide; neither is current) and describe the families.
- extensions/grammars/README.md, "Adding a language": a new language also
  needs its extensions and file names in `file_icons_tinted.rs` (a family
  glyph will do), or the fe-workbench guard fails. Today the README says no
  Rust table changes are needed, so it must change.
- If a reworded doc comment trips kiln-ui's l10n lint, add the allow entry
  to `kiln/crates/kiln-ui/l10n-allow.toml`.

## Implementation notes

- Reused: the `icons!` macro's two blocks (`kiln/crates/kiln-ui/src/file_icons.rs`),
  `TintedIcons`' four tables and lookup unchanged (`file_icons_tinted.rs`),
  the bundled `braces`, `parentheses`, `file-terminal`, `hammer`,
  `sliders-horizontal`, `file-box`, `sigma`, `moon` and `brand-python` glyphs
  for families and dialects, and the screenshot example's `use_settings`,
  `capture_with` and `goldens` (`scenes.rs`).
- 24 SVGs, not 23: Verse (`extensions/grammars/verse`, landed after the spec's
  inventory) takes Tabler's `brand-fortnite`. Less, missing from table D, keeps
  CSS's glyph as a dialect. See `docs/decisions/wqmtak2qpg-grammar-file-icons.md`.
  Every new SVG is byte-identical to its upstream file at the pinned commit
  after the documented edits (metadata comment out, stroke 1.75).
- Licences: `globe` and `microchip` credit `colebemis`, so MIT; the other 11
  Lucide SVGs are ISC. The root THIRD_PARTY.md's Lucide row was also missing
  `bell-off.svg` (kiln's had it); regenerating the row from the directory
  added it, and both prose counts (140 → 160 Lucide, 39 → 50 Tabler) are now
  the directories'.
- Shared code to follow up: the new scene uses a `check_tree` helper added to
  `crates/fe-workbench/examples/screenshots/scenes.rs`. `icons_scene.rs:39-88`
  (out of this card's scope) has the same loop and dark/light settings
  inline; it could become `check_tree(cx, "file_icons", ICONS_SIZE, FILES,
  "src/main.rs")`.
- The fe-workbench guard parses each manifest with `toml::Table` in the test:
  fe-workbench depends on no crate exposing a manifest's `contributes.grammars`
  without a built wasm (fe-registry's `generate` needs one).
- Screenshots (Mac): every golden matches, the new `language_icons_*` among
  them, and `file_icons_*` and `setup_wizard_*` are byte-identical (git status
  clean after `UPDATE_SCREENSHOTS=1`), except `remote_pill_reconnecting`:
  154-157 of 152000 pixels (0.10%, limit 0.10%) in two runs, all on the
  Reconnecting pill's turning spinner ring, a frame-timing difference. This
  card touches neither `Spinner`, `loader-circle` nor the remote scene, and
  the golden is unchanged. The spinner's angle is wall-clock time
  (`kiln-ui/src/spinner.rs`, `EPOCH.elapsed()`), so the ring lands at a new
  angle each run, right at the limit: base 20dbdac passed it once, and a
  later run at e8fd805 matched all 16 goldens, the pill among them.
