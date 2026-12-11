---
task_uid: "01m9ep23nm0djyxsqvjkdfhsc9"
task: "T2466"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "An installed tenmoku.grammar_\u003clanguage\u003e whose files differ from its catalog entry (by name, size or sha256, missing or extra) is rewritten from the entry through fetch_entry_set and write_entry_bundle under Policy::Refresh, for the cached catalog at launch and a refreshed one: grammar_install_update_tests::a_stale_installed_grammar_is_updated_from_the_index"
    required: true
    manual: false
  - id: "C2"
    text: "Nothing is fetched or written under Policy::Off, for a language that is up to date, not installed or not in the catalog, and a failed update is logged once and leaves the old files: grammar_install_update_tests::up_to_date_missing_and_off_are_left_alone"
    required: true
    manual: false
  - id: "C3"
    text: "cargo nextest run -p fastedit passes, including grammar_install_index_tests and the l10n lint"
    required: true
    manual: false
  - id: "C4"
    text: "manual: after the update, sample.erb with editor.shade_embedded on shades only the \u003c% %\u003e islands, not the HTML"
    required: true
    manual: false
---

# Installed registry grammars update when the signed index publishes new files for them (stale ERB/EJS/Handlebars/Jinja installs miss T810's template islands)

# Installed registry grammars update when the signed index publishes new files

User report (12-09): "ERB doesn't seem to be getting formatted properly", with
`extensions/grammars/erb/test/sample.erb` open on main and
`editor.shade_embedded` on. The ERB's HTML gets the embedded-code band, the
band breaks at every `<% %>` row, and its right edge jumps between the window
edge and the text's end.

## Root cause

The repo's ERB grammar is right. T810 (6365ccf65, Dec 4) added
`(template) @template.island` / `(content) @template.text` to
`extensions/grammars/erb/injections.scm`, and with those
`Syntax::checked_embedded_regions` (`crates/fe-syntax/src/syntax.rs:709`)
shades only the `<% %>` islands. The ignored
`fe-workbench` test `erb_shades_its_islands_not_html`
(`crates/fe-workbench/src/tests/embedded_shading_islands2.rs:128`) pins it.

The app doesn't run that query. It runs the copy installed from the registry
on Nov 16: `~/.local/state/tenmoku/extensions/tenmoku.grammar_erb/injections.scm`
has no `@template.island` (sha256 de8cefde..., where the cached signed index,
serial 1796800909 of Dec 9, lists ddf7163b..., the repo's file). Without
islands, `checked_embedded_regions` falls back to the injected layers
(`Layers::regions`, `crates/fe-syntax/src/injection.rs:316`): the combined
`html` layer (every `content` node) plus the `ruby` layer (every `code` node).
That explains each symptom:

1. HTML is shaded because the `html` layer is a shaded layer.
2. The band breaks on rows holding only `<%`, `%>`, `<%- else -%>` and the
   like because the delimiters belong to neither layer.
3. The right edge jumps because `shade` (`crates/fe-workbench/src/embedded_shading.rs:311`)
   gives a row the fragment covers through its line break a
   `RowBackground` band, and a row where it starts or ends partway a
   `Highlight` behind the text only. That's T476's design. With islands,
   the ERB looks like Blade's: lines 2-8 banded, `%>` and each inline `<%= %>`
   shaded behind their text.

Nothing in the app ever updates an installed grammar. `grammar_install.rs`
installs once, when the user asks. After that, `is_installed`
(`crates/fastedit/src/grammar_install.rs:363`) counts it as installed, and the
registry's content-addressed tags (docs/decisions/xb65tqark9-grammar-registry-index.md,
"Why the tags are content-addressed") never reach it. On this machine the
installed `ejs`, `handlebars`, `jinja` (T810 islands), `ruby`, `cobol`,
`objc` and `swift` also differ from the index, all at unchanged `version`s.

## What to build

When the app has a verified catalog and may reach the network on its own
(`grammar_registry::Policy::Refresh`, meaning `update.automatic_checks` is on
and the launch isn't `--perf`, `--wait` or a test), update each installed
grammar extension whose files differ from its catalog entry:

- **Outdated:** an `<extensions>/tenmoku.grammar_<language>` directory whose
  language is in the catalog (`Catalog::get`, which already drops entries this
  app can't load) and whose files don't match the entry's file list
  (`entry.files`, by name, size and sha256). A missing file or an extra file
  counts. The old Nov 16 erb install has no `LICENSE`, and that counts too. A language
  that isn't in the catalog, or isn't installed, is left alone.
- **Update:** use the install path as it is: `fetch_entry_set` then
  `write_entry_bundle` (or `install_entry`). `write_staged`/`publish` already
  replace an existing directory atomically, and the extension loader picks up
  the change live (`crates/fastedit/tests/extension_grammar_swap.rs`). Don't
  write a second installer. Run on the background executor, one language at a
  time. Log a failure (`log::warn!`, target as `grammar_registry`'s `LOG`)
  and go on. Show no toast: the user consented to the install, and
  `update.automatic_checks` covers the app fetching on its own, as it does for
  the index (docs/decisions/xdwbnpg9a4-grammar-registry-client.md, "Off when
  `update.automatic_checks` is off").
- **When:** from `grammar_registry::start`, for every catalog it publishes
  under `Policy::Refresh`: the cached one at launch and a freshly fetched one.
  Covering the cached one matters because a fresh cache (younger than
  `MAX_AGE`) never refreshes, so stale installs would otherwise wait a day.
  Under `Policy::Off`, nothing changes.
- Don't loop. Once the files match, the language isn't outdated. If an entry
  lists a file `allowed_name` refuses (T2404 adds `indents.scm`), the
  install fails before anything is written. Log it once per launch, and don't
  retry it on every catalog.

Tests go in a new `crates/fastedit/src/grammar_install_update_tests.rs`,
declared from `main.rs` beside `grammar_install_index_tests`. Reuse that
module's helpers (`catalog`, `entry`, `fixture_files`, `fetcher`, `served`,
`loader`, `registers`) by making them `pub(super)`; don't copy them.

## Out of scope

- The ERB/HTML shading rules themselves (fe-syntax, embedded_shading.rs): they
  are right once the current query runs.
- `sample.erb`'s `{ }` icon is by design: T2263 gives template languages
  `Icon::Braces` (`kiln/crates/kiln-ui/src/file_icons_tinted.rs:425`).
- Any UI to list or roll back updates.

## Implementation notes

- Reused: `install_entry` (`fetch_entry_set` + `write_entry_bundle`, so
  `write_staged`/`publish`) is the only writer; `Catalog::get`, `extension_id`,
  `sha256_hex`, `grammar_registry`'s `LOG`; and the index tests' helpers, made
  `pub(super)`. `offers` and `Updater` share `baked_url_template`.
- `start` hands `publish` the launch's `Policy` with each catalog.
- `futures` is only a dev-dependency of fastedit, so one-at-a-time is a latest-catalog
  queue worked by a single background task, not an async lock.
- A language whose update fails isn't tried again that launch.
- One choice beyond the spec: a symlinked extension directory is left alone, so
  an update never replaces a developer's own link.
