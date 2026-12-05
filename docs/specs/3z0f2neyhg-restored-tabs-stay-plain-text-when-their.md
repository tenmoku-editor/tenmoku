---
task_uid: "01m8t7xh05k0g6nv3z0f2neyhg"
task: "T504"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "The regression test a_tab_open_before_its_grammar_registers_highlights_once_it_does (new file crates/fastedit/tests/extension_grammar_open_tabs.rs, base API only) fails at the base with an assert_eq and passes with the fix"
    required: true
    manual: false
  - id: "C2"
    text: "Once a non-stale extension grammar batch finishes registering (config.rs register_grammars), every Workbench window's tab editors, and diff sides that have a path, that are plain text, not loading a language and not chosen by hand are detected again; tabs that already have a language, and tabs whose language was chosen by hand, are not changed (a pathless diff side is out of scope: follow-up)"
    required: true
    manual: false
  - id: "C3"
    text: "config.rs references no other crate:: module, so every crates/fastedit/tests file that includes it by #[path] still builds; cargo nextest run -p fastedit passes, extension_grammars.rs, extension_grammar_swap.rs, extension_grammar_comments.rs and extension_disabled.rs unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "The with_extensions doc comment says plain tabs open before a grammar registers are detected again once it does; only the two scope files change"
    required: true
    manual: false
---

# Restored tabs stay Plain Text when their installed grammar registers after launch: re-detect plain tabs once an extension grammar batch registers (Mac T2261)

## Report

On v0.4.0-preview.1 (main 7837c611f): after a restart, the restored tab
`extensions/grammars/jinja/test/sample.jinja` shows no syntax colours and the
status bar says "Plain Text", though the Jinja grammar (a registry-installed
WebAssembly extension, not built in) is installed. Opening the same file once
the app has been up a moment highlights it.

## Root cause (main 8b7bf59b5)

- An installed extension's grammars are registered with fe-syntax on a
  background thread with no signal back: `with_extensions`'s `on_extensions`
  spawns `register_grammars(batch, grammars)` and detaches it
  (crates/fastedit/src/config.rs:226-228; `register_grammars` at :558). Its
  doc says so: "registered with fe-syntax on a background thread, for files
  opened after" (config.rs:182-184).
- A tab's language is detected once, when its editor is made
  (crates/fe-gpui/src/view.rs:634 `resolve_language` ->
  crates/fe-gpui/src/pane_item.rs:884 `detect_language` ->
  `fe_syntax::detect_language_associated`, crates/fe-syntax/src/detect.rs:237,
  whose `language_name_for_path` knows only built-in and already registered
  languages). A restored tab is made at launch, before the wasm grammar has
  compiled and registered, so it detects None: Plain Text.
- Nothing detects it again when the grammar lands. The only re-detects are:
  the grammar prompt's own install, `report_registered` -> `rehighlight`
  (crates/fe-workbench/src/grammar_prompt.rs:931, :967); associations naming
  a pending language, `watch_pending_languages`
  (crates/fe-workbench/src/workbench_root.rs:679); and injection refreshes
  (crates/fastedit/src/grammar_install.rs:324 `refresh_editors`, only editors
  already in the injecting language). The grammar prompt's sweep sees the
  language as installed (`is_installed` counts it on disk,
  crates/fastedit/src/grammar_install.rs:363, whose doc notes "at launch it may
  not have registered yet") and so neither offers nor watches.
- Same mechanism, also fixed here: a grammar that registers while a plain tab
  of its file type is open by any route other than the grammar prompt's
  Install (Extensions: Install from File or Folder / from the registry,
  crates/fe-workbench/src/extension_install.rs:1624; re-enabling a disabled
  extension; a grammar extension dropped into the extensions directory) leaves
  that tab plain until it's reopened.

## Fix

In crates/fastedit/src/config.rs only:

- Keep registration on the background thread, but have the `on_extensions`
  closure follow the background task with a foreground step: once
  `register_grammars` returns for a batch that wasn't superseded (not stale),
  detect again the language of every plain-text tab in every window.
- "Plain-text tab": every `fe_workbench::Workbench` window's panes' tab editors
  (`workbench.pane_group(cx).panes()`, `tab.editor()`), plus both sides of a
  `fe_gpui::DiffView` tab, whose editor has no syntax, isn't loading one
  (`EditorView::is_loading_language`) and whose language wasn't chosen by hand
  (`EditorView::is_language_chosen`): call `EditorView::detect_language`. For a
  diff, a side with a path the same way, then `DiffView::detect_languages_again`
  for the sides with none (it skips sides picked by hand), as
  `Workbench::detect_languages_again` does (workbench_root.rs:421). Tabs
  that already have a language are left alone, so a withdrawn or disabled
  grammar's behaviour (extension_disabled.rs) doesn't change.
- `register_grammars` may return whether it ran to the end (and nothing when
  stale) so the foreground step runs once per finished batch.
- Write the walk inside config.rs with fe_workbench / fe_gpui public API only:
  the fastedit integration tests include config.rs by `#[path]` with only
  theme.rs beside it, so a `crate::grammar_install` (or any other `crate::`)
  reference breaks every one of them. `grammar_install::refresh_editors`
  (grammar_install.rs:324) is the walk to copy, not call.
- Update the `with_extensions` doc (config.rs:182-184): grammars register for
  files opened after, and plain tabs open before are detected again once their
  batch registers.

## Regression test

New file `crates/fastedit/tests/extension_grammar_open_tabs.rs`, set up as
`crates/fastedit/tests/extension_grammar_comments.rs` is (`#[path]` config.rs
and theme.rs, `Config` with `config::register_commands`, `watch_with` a
`batch_channel` whose sender the test keeps, `config::with_extensions`,
`kiln::init`, a `Workbench` window), written against base API only:

`a_tab_open_before_its_grammar_registers_highlights_once_it_does`:
1. An empty extensions directory under a tempdir state; a project folder with
   `a.jsonx_late` holding `{"a": 1}\n`. Load the app, open a workbench on the
   folder, open `a.jsonx_late`: its editor is plain text (syntax None).
2. Write a grammar extension (the JSON fixture,
   `../fe-syntax/tests/fixtures/tree-sitter-json.wasm`, language `jsonx_late`,
   `extensions = ["jsonx_late"]`, a `highlights.scm` of `(string) @string`)
   under the extensions directory and send the batch
   (`sender.send(vec![extensions])`), as extension_grammars.rs does to reload.
3. Wait (bounded, as `registered` there) for `fe_syntax::language_by_name`
   to have it, then draw/park for up to 30 s until the same editor's language
   is `jsonx_late` or time runs out.
4. `assert_eq!(language, Some("jsonx_late"))` on the same editor entity.

At base the grammar registers but the open editor stays plain: the assert_eq
fails (an assertion, not a panic message, so Regatta counts it as a failure).
This is the launch race with its order made deterministic: a restored tab is
exactly a tab whose editor was made before its batch registered.

## Out of scope

- No change to the grammar prompt, the registry client, fe-syntax, fe-gpui or
  fe-workbench.
- Withdrawn/disabled grammars: tabs showing them keep today's behaviour.
- Tabs whose language was chosen by hand are never touched.

## Implementation notes

- Reused `grammar_install::refresh_editors`'s walk (crates/fastedit/src/grammar_install.rs:324) as the model for the window/pane/tab/diff walk, copied into config.rs because config.rs can't reference `crate::` modules (C3). Used `EditorView::detect_language`, `is_loading_language` and `is_language_chosen`, and `fe_workbench::Workbench::pane_group`.
- Follow-up: a diff side with no path goes by the compared file's name, which only `DiffView::detect_languages_again` (crates/fe-gpui/src/diff_view.rs:474) knows, and it re-detects every pathless side. A pathless side stays plain until reopened after its grammar registers. Fixing it per side needs a `DiffView` change in fe-gpui (out of scope).
- The test helpers `install`, `window`, `draw`, `open` in tests/extension_grammar_open_tabs.rs (:37, :69, :84, :93) copy those in tests/extension_grammar_comments.rs (:41, :93, :107, :116); the shared home would be a test support module for the fastedit tests (out of scope).
- The test file holds `"a"` rather than `{"a": 1}`: content starting with `{` is sniffed as JSON, so the tab wouldn't be plain before the grammar registers.
