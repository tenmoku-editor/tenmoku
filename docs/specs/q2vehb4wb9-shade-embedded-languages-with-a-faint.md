---
task_uid: "01m8hss797n3f8ycq2vehb4wb9"
task: "T476"
rev: 3
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "Syntax::embedded_regions returns the JSON body range of crates/fe-syntax/tests/embedded_regions.rs's Markdown json-fence sample (the JSON layer a .http body injects; extensions/grammars/http reaches this trunk with the Mac sync, so an .http assertion is a follow-up), the style and script ranges of an HTML sample and a Markdown fence, and returns none for markdown_inline, comment and regex layers (test embedded_regions_skip_decorative_layers in crates/fe-syntax/tests/embedded_regions.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "For Blade, Twig and PHP samples, embedded_regions returns the template islands (php_only/directive/parameter, braces and statements, \u003c?php blocks) and never the injected HTML (test blade_twig_php_shade_islands_not_html in crates/fe-syntax/tests/embedded_regions.rs, #[ignore]d because Blade and Twig are wasm-only and PHP a non-default feature: it passes on the lane host after scripts/build-grammar-wasm.sh blade twig php php_only, with cargo nextest run -p fe-syntax --test embedded_regions --run-ignored all)"
    required: true
    manual: false
  - id: "C3"
    text: "Every bundled theme in crates/fe-config/themes, Increase Contrast included, sets editor.embedded_background, very faint, with text contrast floors kept (crates/fe-config/tests/embedded_background_token.rs; crates/fe-config/tests/editor_palette.rs and minimap_theme_keys.rs still pass)"
    required: true
    manual: false
  - id: "C4"
    text: "With the workbench flag on, a Markdown file with a json fence (the .http body case) gets Tint::Embedded decorations whose rows read as one block (interior rows extend to row end, via Highlight through the newline or RowBackground; no new DecorationKind), tested in crates/fe-workbench/src/tests/embedded_shading.rs"
    required: true
    manual: false
  - id: "C5"
    text: "With the flag at its default (off), the same file produces no embedded decorations and spawns no work (test embedded_shading_off_by_default in crates/fe-workbench/src/tests/embedded_shading.rs); marks follow ordinary edits and clear when the layer goes (the stale-parse and retry-budget corners, review F5 and F7, are the follow-up card, the user's findings_override)"
    required: true
    manual: false
---

# Shade embedded languages with a faint background: injected fragments (.http bodies, HTML style/script, Markdown fences) and Blade, Twig and PHP template islands, off by default

# Shade embedded languages: a faint background behind injected fragments and template islands (off until the setting card lands)

JetBrains tints template-language code and the request body of an .http request so the language change is visible at a glance. Do the same, behind a flag that is OFF.

## Source
- `Syntax::injected_nodes(range)` (crates/fe-syntax/src/syntax.rs:673, `InjectedNode` in injection.rs:108) lists nodes of kept layers, but not a layer's own byte ranges. Add `Syntax::embedded_regions(range) -> Vec<EmbeddedRegion { language: &'static str, ranges: Vec<Range<usize>> }>` (struct in injection.rs, re-exported in lib.rs next to `InjectedNode`), reading the kept layers like `Layers::nodes` (injection.rs:228). Nothing is parsed there, as for injected_nodes.
- Shade only real language changes: a short const exclude list in code skips a layer whose language is the host's family or decorative (markdown to markdown_inline, doc-comment and comment injections, regex, the host language itself). Test it with the list's entries.

## Ordinary files
Shade each included range of a non-excluded layer: .http JSON/XML/GraphQL bodies (extensions/grammars/http/injections.scm), HTML `<style>`/`<script>`, Markdown fences, SQL in strings.

## Template grammars (inverted)
A grammar opts in by capturing host nodes as `@template.island` in its own injections.scm (no manifest key, so no config.rs/language.rs plumbing; verify the query loader accepts an unknown capture name and that injection matching ignores it). When a language's injections.scm has any `@template.island`, Syntax exposes the islands' ranges as EmbeddedRegion (language = host) and its injected layers (the HTML) are NOT shaded, else the whole page is shaded. This card marks Blade (extensions/grammars/blade/injections.scm: `php_only`, directive and `parameter` nodes), Twig (extensions/grammars/twig/injections.scm: the `{{ }}`, `{% %}` and `{# #}` nodes; read the grammar's node-types) and PHP (extensions/grammars/php/injections.scm: the `<?php ... ?>` islands, whose injected text is HTML; shade the PHP, not the HTML). Plain `.php` shading of the PHP islands is the same inversion. Jinja, ERB, EJS, Handlebars, Liquid, Razor, Vue/Svelte/Astro are the follow-up card.

## Drawing
New `Tint::Embedded` (fe-editor decorations.rs `Tint`), mapped in fe-gpui/src/element/decorations.rs to a new theme colour `embedded_background`. Use `DecorationKind::Highlight`. A fragment spanning rows must read as one block: first try extending each non-final row's Highlight through its newline; if the painter does not paint past the line end, emit `DecorationKind::RowBackground` (same Tint arm) for interior rows and Highlight only on the first and last rows' text. Do not add a new DecorationKind. Producer modelled on spell_squiggles.rs (provider per editor, redraw after each draw, rows in view plus margin); new file crates/fe-workbench/src/embedded_shading.rs. All marks gated through one function `embedded_shading_enabled(&Workbench) -> bool` that reads a plain field defaulting to false; the setting card flips it from `editor.shade_embedded`. Tests set the field directly.

## Theme token
`[editor] embedded_background` in crates/fe-config/src/theme.rs (EditorColors key list near debug_current_line, ~line 251) and every bundled theme file under crates/fe-config/themes (13 files), very faint (about 4-6% alpha of the foreground over the background; Increase Contrast must keep text contrast floors, check against the existing design-token tests such as crates/fe-config/tests/editor_palette.rs and minimap_theme_keys.rs). fe-gpui/src/theme.rs and lib.rs carry the field; crates/fastedit/src/theme.rs maps it.

## Criteria
See card. Linux-OK: no macOS needed.

## Implementation notes

- **No .http grammar on main.** `extensions/grammars/http` (T375, Mac T1901, a22cc913) is only on the argon-batch branches, so the .http cases use a Markdown ` ```json ` fence, the same JSON layer an .http body injects. The http grammar needs nothing extra: its body injections are ordinary layers.
- **Shading rule** (`injection.rs`): each kept layer records `shaded` when it's made. A layer is shaded unless its language is in `UNSHADED` (inline markup, doc-comment languages, regex, format verbs), its content is a comment or sits in one (C#'s XML doc comments, Gleam's Markdown docs), or it's in the same family (`FAMILIES`) as its context. The context is the nearest shaded layer's language, or the host's, so a Rust fence in a Rust doc comment isn't shaded, while Markdown's inline HTML is.
- **Template islands**: `@template.island` and `@template.text` (the template's own text) patterns are disabled in the injections query and compiled as a second query (`Islands`), so only template languages pay for it. Template text inside an island is cut out; text that holds an island (Blade's elements) isn't. Islands with only spaces or tabs between them are joined (`@if ($x)`), and blanks at an island's ends are trimmed. PHP's island is the whole `program` less its `text` (review F1): outside its HTML a PHP file is all PHP, so a block over rows stays one island, blank rows and indentation included, however the code nests. When the island query stops at its deadline or `MAX_INJECTIONS`, there are no islands rather than one over text not yet found (F3); `Syntax::checked_embedded_regions` reports it as incomplete.
- **Template text search** (F2): a file whose template text is only blanks has no islands, so a pure-PHP file isn't one big shaded block. The search runs from the tree's start a window of bytes per query (64 KiB, halved after a query that ran out of time, doubled after one that didn't, 4 KiB–1 MiB) within the query budget. It is resumable (`TextSearch`): only Found and Absent are final answers, kept until the next parse, and a search still under way restarts after an edit. While it's incomplete the producer asks for another draw, up to 16 times for each version of the text. It keeps the marks it has only if they were set at the current text; after an edit they go until the islands are found, since an edit inside a marked island would stretch them over text that isn't the island's (review F5).
- **Off** (F4): the after-draw sync runs while shading is on, and after it goes off until every provider it gave out has been taken from every open editor, a split's copies too. A workbench that has always had it off schedules nothing.
- **Drawing**: interior rows use `RowBackground`, because a Highlight stops at the row's text. The first and last rows get a Highlight when the fragment starts or ends partway along them. Both resolve to `embedded_background` unfaded (`diff_color`). Marks sit at priority -1. The producer runs synchronously after each Workbench draw, for the rows in view ±50 (`rows_to_check`), and spawns nothing. Its marks are replaced only when they change, so a redraw doesn't loop.
- **Theme**: `embedded_background` is the foreground at 0x0d (5%). Increase Contrast fades it with `room_for_text` like `active_line`. The test holds the foreground to AA on the band. AAA can't hold for every syntax colour: Catppuccin Latte's foreground is 7.06:1 on its background, and any visible tint takes it under 7, as its caret line does.
- **Outside the listed scope**: `crates/fe-workbench/src/workbench.rs` (the field and the after-draw hook, where the Workbench struct and its render are), and `crates/fe-syntax/queries/php-injections.scm` (`php_extension_is_as_built_in` requires it to equal the extension's query).
- **C2** loads Blade's, Twig's and PHP's wasm modules, which the gate can't build, so `blade_twig_php_shade_islands_not_html` is `#[ignore]`. It passes after `scripts/build-grammar-wasm.sh blade twig php php_only` (whose parity run still passes with the new captures), with `cargo nextest run -p fe-syntax --test embedded_regions --run-ignored all`.
- `crates/fastedit/src/theme.rs` needed no change. The palette carries the key through, and a theme whose `[editor]` table leaves it out gets the bundled palette's.
- Review F6 (low, follow-up): three range-union helpers (`injection::merge`, `embedded_shading::merged`, fe-gpui's `merged_ranges`) could become one in a lower-level crate.
- Review round 1 of rev 3. F8: Blade's `@template.text` covers every top-level HTML form, including `<script>`, `<style>`, the doctype, entities and comments as well as elements and text, so a page of only those still has its islands. F9: blanks at an island's ends are trimmed whole, a 4 KiB step at a time under the query deadline (incomplete if the deadline passes), not up to a cap. F5 and F7 are deferred to T500.
