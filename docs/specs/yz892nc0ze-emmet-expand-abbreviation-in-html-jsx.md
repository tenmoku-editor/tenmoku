---
task_uid: "01m9cd8e5kbq0xkcyz892nc0ze"
task: "T2444"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-config test file emmet_settings passes: [emmet] defaults (enabled, tab, completions on; the default languages list), a languages override, an unknown key warned"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::emmet_context pass: Html in .html text, Css inside \u003cstyle\u003e in HTML and in a .css rule body, None in a .css selector, Jsx in TSX children, None in TSX code outside JSX, None in an HTML comment and a JS string, None with enabled = false and for a language removed from languages. The Vue (\u003cstyle\u003e Css, {{ }} None) and ERB (\u003c% %\u003e None) cases need wasm grammars the gate doesn't build: they stay as #[ignore = needs scripts/build-grammar-wasm.sh] tests (precedent embedded_shading_islands2.rs), run locally, with that run noted in Implementation notes"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench tests tests::emmet_expand pass: emmet.expand_abbreviation turns ul\u003eli.item*3 into three li with the caret in the first and editor.tab moving to the second; m10 in a .css rule becomes margin: 10px;; label[for=a] in TSX children uses htmlFor; an unknown word changes nothing; one undo restores the abbreviation"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench tests typed_command_ids_tests and command_catalog_tests pass with emmet.expand_abbreviation listed"
    required: true
    manual: false
---

# Emmet: Expand Abbreviation in HTML, JSX, Vue, Svelte, Astro, templates and CSS (CSS inside <style>, HTML inside JSX, nothing in template islands), with an [emmet] settings table

# Emmet: Expand Abbreviation in HTML, JSX, Vue, Svelte, Astro, templates and CSS, with an [emmet] settings table

The first visible Emmet slice: the command "Emmet: Expand Abbreviation"
expands the abbreviation before the caret through `fe-emmet` (cards 01–02)
and the editor's snippet engine, choosing HTML, JSX or CSS by where the
caret is (CSS inside `<style>`, HTML inside JSX, nothing inside a template
island, a string or a comment). Settings `[emmet]` turn it off or choose
the languages. Tab is the next card. Design: `the Emmet design (drafting notes)`.

## What to build

### Settings (fe-config)

A new top-level `[emmet]` table (`EmmetSettings` in
`crates/fe-config/src/settings.rs`):

- `enabled: bool` (true): Emmet anywhere.
- `tab: bool` (true): Tab expands (read by the next card; declared here so
  the table lands whole).
- `completions: bool` (true): offered in the completion menu (the Emmet completion card).
- `languages: Vec<String>`: fastedit language names Emmet works in.
  Default: `html, javascript, tsx, vue, svelte, astro, erb, ejs, blade,
  php, twig, handlebars, css, scss, less`. A language outside the default
  list that a user adds is treated as HTML.

Schema, template, the template's l10n and the qps-ploc fixture as the
`editor.shade_embedded` precedent; Settings UI labels in
`crates/fe-workbench/l10n/en-US/settings.ftl`
(`workbench-settings-label-emmet-*`).

### Where the caret is (fe-workbench)

`crates/fe-workbench/src/emmet.rs`:
`pub(crate) fn syntax_at(view: &EditorView, offset: usize, settings: &EmmetSettings) -> Option<fe_emmet::Syntax>`:

1. `enabled`, and the buffer's language (`view.syntax()?.language().name()`)
   in `languages`; a syntax whose `version()` isn't the buffer's, or that
   `needs_parse()`, answers `None` (no guessing on a stale tree).
2. The innermost injected layer covering the caret,
   `Syntax::injected_nodes(at..at + 1)` (`crates/fe-syntax/src/syntax.rs:684`,
   read as `crates/fe-workbench/src/spell_ranges.rs:273` does): `css`,
   `scss`, `less` → `Css`; `html` → `Html`; `javascript`, `tsx` → `Jsx`
   only when an ancestor is `jsx_element`/`jsx_fragment` and the caret is in
   its children (a `jsx_text` or between children), else `None`. With no
   layer, the buffer's own language decides by the same rule.
3. A language whose injections capture `@template.island` (erb, ejs,
   blade, php, twig, handlebars, vue, svelte, astro, jinja, razor):
   when step 2 found no layer, the caret in an island
   (`Syntax::checked_embedded_regions`, `syntax.rs:709`; incomplete counts
   as in one) → `None`; else `Html`.
4. A string or comment at the caret (the node kinds up from the caret, as
   `spell_ranges.rs` `is_string_kind` and its comment test read them) →
   `None`.
5. `Css` only at a declaration's start inside a block: an ancestor `block`
   and not inside a `selectors`/`declaration` value (tree-sitter-css,
   scss and less node names; pin them in tests).

### The command

`emmet.expand_abbreviation`, "Emmet: Expand Abbreviation", context
`editor`, a typed command in `crates/fe-workbench/src/workbench_commands.rs`
running `crate::emmet::expand(editor, cx) -> bool`:

- one caret, empty selection, `syntax_at` is `Some`; the row up to the
  caret through `fe_emmet::extract`; a bare word only if
  `fe_emmet::is_known`;
- `fe_emmet::expand` with `SelfClosing::Html` (Jsx always `/>`);
- `Snippet::parse(&expansion.snippet)` then
  `view.model_mut().insert_snippet(start..caret, &snippet)`
  (`crates/fe-editor/src/snippet.rs:1099`), as `snippet_picker.rs:232`
  inserts, in one undo step; a read-only editor refuses as Insert Snippet
  does;
- nothing to expand: a status message "No abbreviation to expand"
  (`editor.ftl`), and `false` for the next card's fallback.

### Docs

`docs/user/src/editing.md` (an Emmet section with the examples above),
`docs/user/src/reference/settings.md`, `docs/user/src/reference/commands.md`.

## Files

- `crates/fe-config/src/settings.rs`, `crates/fe-config/settings.schema.json`,
  `crates/fe-config/settings-template.toml`,
  `crates/fe-config/l10n/en-US/settings.ftl`,
  `crates/fe-config/l10n/en-US/settings-template.ftl`,
  `crates/fe-config/tests/fixtures/qps-ploc/settings-template.ftl`,
  `crates/fe-config/tests/emmet_settings.rs` (new)
- `crates/fe-workbench/Cargo.toml` (fe-emmet), `Cargo.lock`,
  `crates/fe-workbench/src/emmet.rs` (new), `crates/fe-workbench/src/lib.rs`,
  `crates/fe-workbench/src/workbench_commands.rs`,
  `crates/fe-workbench/src/typed_command_ids_tests.rs`,
  `crates/fe-workbench/src/command_catalog_tests.rs`,
  `crates/fe-workbench/l10n/en-US/commands.ftl`,
  `crates/fe-workbench/l10n/en-US/editor.ftl`,
  `crates/fe-workbench/l10n/en-US/settings.ftl`,
  `crates/fe-workbench/src/tests/mod.rs`,
  `crates/fe-workbench/src/tests/emmet_context.rs` (new),
  `crates/fe-workbench/src/tests/emmet_expand.rs` (new)
- `docs/user/src/editing.md`, `docs/user/src/reference/settings.md`,
  `docs/user/src/reference/commands.md`

## Precedent

`5451d0e4d` (setting `editor.shade_embedded`: the fe-config files, Settings
UI label, docs); `77396842d` (notebook: typed commands in
`workbench_commands.rs`, `typed_command_ids_tests.rs`,
`command_catalog_tests.rs`, `commands.ftl`); `7abe89ca8` (Insert Snippet:
inserting through the snippet engine from the workbench).

## Reuse

- `fe_emmet` (cards 01–02) for extract/expand; don't parse here.
- Snippet engine: `Snippet::parse`, `EditorModel::insert_snippet`.
- `Syntax::injected_nodes` / `checked_embedded_regions` for the language at
  the caret; `spell_ranges.rs`' string/comment tests (call or move them to a
  shared `pub(crate)` helper; don't copy the kind lists).
- Stand-in languages in tests: the helpers `crates/fe-workbench/src/tests/`
  already uses for embedded shading (`embedded_shading_islands2.rs`), so
  ERB/Vue islands resolve without the registry.

## Tests (new files)

- `crates/fe-config/tests/emmet_settings.rs`: defaults; `languages`
  overrides; unknown key warned.
- `tests::emmet_context`: `syntax_at` answers `Html` in `.html` text,
  `Css` inside `<style>` (html and vue) and in a `.css` rule body, `None`
  in a `.css` selector, `Jsx` in TSX children, `None` in TSX code outside
  JSX, `None` in an ERB `<% %>` island and Vue `{{ }}`, `None` in an HTML
  comment and a JS string, `None` with `enabled = false` and for a language
  removed from `languages`.
- `tests::emmet_expand`: `ul>li.item*3` then the command in an HTML buffer
  gives the expansion with the caret in the first `<li>`, and `editor.tab`
  moves to the second; `m10` in a `.css` rule gives `margin: 10px;`;
  `label[for=a]` in TSX children gives `htmlFor`; `hello` (unknown word)
  changes nothing; one undo restores the abbreviation.

## Implementation notes

- Reused: `fe_emmet::{extract, expand, is_known}`; `Snippet::parse` and
  `EditorModel::insert_snippet` (one transaction: the typed abbreviation and
  its expansion undo separately, which `emmet_expand` pins);
  `spell_ranges::{is_string_kind, is_comment_kind}`, made `pub(crate)`;
  `toast::show(Toast::info(..))` for the notices, as `spell_commands.rs`
  does. Tests: `embedded_shading`'s `workbench`/`open`/`write`,
  `embedded_shading_islands2.rs`' `load`, `tests::toasts`; `run_command` in
  `tests/mod.rs` gained `run_command_in` (a command invoked in given key
  contexts), which replaces `typed_command_ids_tests.rs`' private `run_in`,
  rather than another local `run`.
- Out of scope, two visibility changes so the spec's named stand-in helper
  is reused rather than copied: `tests/embedded_shading.rs`
  (`pub(super) mod islands2`) and `tests/embedded_shading_islands2.rs`
  (`pub(in crate::tests) fn load`). The qps-ploc fixture the scope lists at
  `crates/fe-config/tests/fixtures/` is at
  `crates/fe-config/src/tests/fixtures/qps-ploc/settings-template.ftl`.
- Vue and ERB are WebAssembly grammars that only
  `scripts/build-grammar-wasm.sh vue erb` builds, and the gate doesn't, so
  `emmet_context`'s `vue_style_island_and_text` and `erb_island_and_text`
  are `#[ignore = "needs scripts/build-grammar-wasm.sh ..."]`, as the
  islands2 tests are (C2, rev 2). Local run, 2026-12-14, on the rev-2 branch
  with `scripts/build-grammar-wasm.sh vue erb` built:
  `cargo nextest run -p fe-workbench --run-ignored all -E 'test(/emmet/)'`:
  15 tests run, 15 passed, both of them among them. With the island check
  disabled both fail.
- `syntax_at` reads the byte before the caret (the abbreviation's last),
  not the one after: at a row's or the buffer's end, or before `</style>`,
  the byte after is outside the layer or the text.
- The innermost layer is the one whose tree's root spans least; a
  combined layer (ERB's HTML) is only among them when one of its own ranges
  holds the caret, as `injected_nodes` filters.
- Step 3 runs for any language with no layer at the caret:
  `checked_embedded_regions` there is empty for a language without islands
  (no layer, no region), so only template languages' islands answer `None`.
- Beyond the spec: HTML is `None` inside a tag (`start_tag`, `end_tag`,
  `self_closing_tag`); CSS counts a `declaration` as a declaration's start
  when all of it is before the caret but its `;`, with no space in it,
  since `d:f` parses as one; `color: re|` and `margin:10|px;` stay `None`.
  SCSS and Less are WebAssembly grammars the gate doesn't build; their
  `block`/`declaration` names are tree-sitter-css's, pinned on CSS only.

### Review round 1

- F1: `context_at` (the tree-reading half of `syntax_at`, taking a
  `Syntax` so tests can drive one without a window) highlights the caret's
  row first, up to 4 asks as a query cut short gets more time, and answers
  `None` unless it finishes, as `spell_ranges.rs` guards its reads with
  `checked_highlights`. Highlighting is what reparses the injected layers
  at the current version; a grammar not compiled yet leaves it unfinished.
  Tests: `an_injected_grammar_not_compiled_yet_is_none_till_it_is`,
  `an_edit_is_read_from_injected_layers_parsed_since`.
- F2: see above; `margin:10|px;` and `d:f|;` pinned.
- F3: a string or comment of the host or of any layer at the caret is
  `None`, not only the innermost layer's: `tagged_templates_are_strings`
  (JS `html`/`css` tagged templates, and one in HTML's `<script>`).
- F4: with no layer at the caret, `host_text` says whether the host's nodes
  are its HTML: ERB, EJS, Twig, Handlebars, Jinja, Razor and gohtml inject
  theirs as an `html` layer, so no layer is code; PHP's and Blade's are
  their `@template.text` node kinds (`text`; Blade's `element`, `text`,
  ...), so `<?php\nul|;` (no template text, so no islands) is `None`.
  `php_code_is_not_html` runs with `--features php`, which the gate
  doesn't enable; it passes locally.
- F5, deferred sharing: `emmet_settings.rs:11`'s `load` is one of 26 copies
  of the same temp-file settings loader in `crates/fe-config/tests/`, all
  outside this card's scope: vim_preset_setting.rs:5,
  vim_search_settings.rs:5, vim_which_key_group_setting.rs:6,
  vim_remap_setting.rs:5, vim_remap_insert_mode.rs:5,
  vim_highlight_yank_setting.rs:5, minimap_settings.rs:6,
  editor_inline_diagnostics_setting.rs:11, vim_inccommand_setting.rs:7,
  vim_quick_scope_setting.rs:7, vim_jump_on_s_setting.rs:5,
  vim_jump_style_setting.rs:9, update_settings.rs:5,
  default_color_decorators_setting.rs:9, vim_setting.rs:6,
  auto_save_setting.rs:6, vim_regex_time_limit_setting.rs:5,
  editor_cursor_line_setting.rs:7, editor_scroll_off_setting.rs:7,
  editor_line_numbers_setting.rs:9, editing_settings.rs:5,
  clipboard_settings.rs:10, vim_which_key_setting.rs:6,
  vim_clipboard_setting.rs:5, auto_fetch_setting.rs:6. A follow-up can
  move it to a `tests/support` module every one of them includes.
- Settings come from the app's `kiln::GlobalSettings`, defaults without a
  settings service. `emmet.tab` and `emmet.completions` say "Not in effect
  yet", as `[clipboard]`'s unread keys do.
