---
task_uid: "01m954pw2v5brvm2bjrfjq9f47"
task: "T832"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "The regression test a_detected_tab_takes_a_grammar_that_registers_for_its_file (new file crates/fastedit/tests/extension_grammar_retake_tabs.rs) fails at base and passes: an a.retake.json tab on built-in json becomes jsonx_retake once an extension claiming retake.json registers"
    required: true
    manual: false
  - id: "C2"
    text: "a_tab_chosen_by_hand_keeps_its_language_when_a_grammar_registers and a_tab_on_another_file_keeps_its_language pass: a tab whose language was set by hand (is_language_chosen) and an a.json tab are not re-detected"
    required: true
    manual: false
  - id: "C3"
    text: "After a non-stale batch, a tab or diff side with a path that is not loading or chosen is re-detected if plain (unchanged) or if language_name_for_path names a language extensions registered that differs from its current one; extension_disabled.rs, extension_grammar_swap.rs and extension_grammar_open_tabs.rs pass unchanged in behaviour"
    required: true
    manual: false
  - id: "C4"
    text: "config.rs references no other crate:: module (every crates/fastedit/tests file that includes it by #[path] still builds); helpers moved to crates/fastedit/tests/support/extension_tabs.rs are shared, not copied; the with_extensions doc says which open tabs are detected again"
    required: true
    manual: false
---

# Restored tabs keep an earlier language when a more specific extension grammar registers after launch: re-detect a tab whose file a newly registered grammar now claims, unless its language was chosen by hand (Mac T2378)

## Report

Follow-up on T2261 (main 6ed32eeb4), first seen designing T2283 (XSLT).
T2261 re-detects a tab once an extension grammar batch registers only if the
tab is **plain**. A tab that detection already gave some language, because a
built-in or another registered language claimed its file before a more
specific extension grammar registered, keeps the earlier language until it is
reopened.

Reproducible on main today, with no new grammar:

- `foo.blade.php` restored at launch with the Blade extension installed: at
  launch only the built-in `php` claims it (`php` Def,
  crates/fe-syntax/src/language.rs:1022), so the tab is PHP. Blade
  (`extensions/grammars/blade/extension.toml:12`,
  `extensions = ["blade.php"]`) then registers on the background thread, and
  a compound extension now wins over the built-in's plain one
  (`owner_for_path`, language.rs:252-262, 282), but the tab is not plain, so
  `detect_plain_tabs_again` (crates/fastedit/src/config.rs:622-652) skips it
  (`view.syntax().is_none()`, config.rs:645). It stays PHP.
- Same for `*.component.html` (Angular over built-in `html`), and for any
  route other than the grammar prompt's Install (Extensions: Install from File
  or Folder / registry, re-enabling an extension) while such a tab is open.
- After T2283, a restored `.xsl` tab stays `xml` once XSLT registers (T2283's
  "Installed at launch" bullet names this card's job).

The grammar prompt's own install already handles this, for its one language:
`rehighlight_editor` (crates/fe-workbench/src/grammar_prompt.rs:997-1019)
re-detects a tab whose path now names the language, unless the language was
chosen by hand.

## Fix (crates/fastedit/src/config.rs)

- `register_grammars` (config.rs:582) returns the names of the languages
  extensions have registered once the batch ran to the end (the keys of its
  `REGISTERED` map), `None` when a newer batch stopped it, in place of the
  `bool`. The `on_extensions` closure (config.rs:244-251) passes them to the
  foreground step.
- In the foreground step (rename `detect_plain_tabs_again` if its name no
  longer fits), each tab editor and each diff side with a path, as found
  today, is detected again (`EditorView::detect_language`) when it isn't
  loading a language, its language wasn't chosen by hand, and either:
  - it is plain (today's rule, unchanged), or
  - `fe_syntax::language_name_for_path(path)` names one of the batch's
    registered languages and that isn't the tab's current language
    (`view.syntax()`'s language name).
- **Chosen by hand vs detected.** `EditorView::is_language_chosen`
  (crates/fe-gpui/src/view.rs:863) is true after `set_language`
  (view.rs:810-811: Change Language Mode) and after `resolve_language`
  takes the host resolver's language (pane_item.rs:838-848, e.g. a choice
  carried to a split, pane_item.rs:1932); `detect_language` clears it
  (pane_item.rs:906). So a tab whose language was chosen by hand is never
  re-detected, whatever registers; only detected languages move.
- **Only towards an extension's language.** The second rule fires only when
  the path's language is one extensions registered, so a withdrawn or disabled
  grammar's tabs are left as today (a `.blade.php` tab on Blade whose
  extension is disabled is not moved to built-in PHP here), and a tab whose
  path still names a built-in is never touched. `detect_language` itself still
  puts a modeline and `files.associations` first, so a `.blade.php` file
  associated with `php`, or with a `vim: ft=php` modeline, stays PHP (the call
  changes nothing when the result is the current language).
- Keep the T2261 constraint: config.rs uses only fe_workbench / fe_gpui /
  fe_syntax public API and no other `crate::` module (every
  crates/fastedit/tests file that includes it by `#[path]` must still build).
- Update the `with_extensions` doc (config.rs:184-185): plain tabs, and tabs
  whose file a newly registered grammar now claims, are detected again once
  it registers, unless their language was chosen by hand.

## Tests

- New `crates/fastedit/tests/support/extension_tabs.rs`: move the helpers of
  `crates/fastedit/tests/extension_grammar_open_tabs.rs` (`SERIAL`, `install`,
  `registered`, `window`, `draw`, `open`, `load`) into it, unchanged but
  `pub(crate)`, referring to the including binary's `crate::config`.
  `extension_grammar_open_tabs.rs` includes it
  (`#[path = "support/extension_tabs.rs"] mod extension_tabs;`) and keeps
  its one test unchanged. Don't copy the helpers into the new file
  (AGENTS.md).
- New `crates/fastedit/tests/extension_grammar_retake_tabs.rs`, including
  config.rs, theme.rs and the support file the same way:
  - `a_detected_tab_takes_a_grammar_that_registers_for_its_file`
    (regression; fails at base): open `a.retake.json`; it is the built-in
    `json`. Install an extension with the JSON fixture grammar as language
    `jsonx_retake`, `extensions = ["retake.json"]`; send the batch; wait for
    it to register; the tab becomes `jsonx_retake` (poll with a deadline as
    the existing test does).
  - `a_tab_chosen_by_hand_keeps_its_language_when_a_grammar_registers`: open
    `b.retake.json`, `set_language(Some("json"))` on its editor, install as
    above; after registration plus a few drawn frames it is still `json`.
  - `a_tab_on_another_file_keeps_its_language`: an `a.json` tab open at the
    same time stays `json`.
  All tests use base API only; no test-only switch is needed in src.
- Existing `crates/fastedit/tests/extension_grammar_open_tabs.rs`,
  `extension_disabled.rs` and `extension_grammar_swap.rs` pass unchanged.

## Out of scope / notes

- Diff sides with no path (`DiffView::detect_languages_again`) are not
  changed here.
- `rehighlight_editor` (grammar_prompt.rs:997) applies the same path rule
  for one language; config.rs can't call it (private, fe-workbench).
  Record in `## Implementation notes` that the "path now names a registered
  language, not chosen by hand" check exists in both places, with file:line,
  for a follow-up to share it.

## Implementation notes

- Reused: the `extension_grammar_open_tabs.rs` helpers, moved to `crates/fastedit/tests/support/extension_tabs.rs` and shared by both binaries.
- The "path now names a registered language, not chosen by hand" check exists twice: `detect_tabs_again` in crates/fastedit/src/config.rs and `rehighlight_editor` in crates/fe-workbench/src/grammar_prompt.rs:997. A follow-up could share it.
- `extension_grammar_swap` fails here ("jsonx_swap not (re)registered") with and without this change.
