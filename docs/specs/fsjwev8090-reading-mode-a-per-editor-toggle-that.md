---
task_uid: "01m7th4j3d3z4t7xfsjwev8090"
task: "T703"
rev: 11
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "reading_mode_tests::rust_doc_comments_fold_and_get_a_reserve_block: `///`, `//!` and `/** */` comments in a Rust fixture are folded and each has a Reserve block above it whose Markdown is the comment text with decoration stripped. Consecutive line doc comments combine into one block only when nothing but whitespace sits between them: a run split by code becomes separate blocks and the code between them stays visible, with one unit test for the split case (review F1)."
    required: true
    manual: false
  - id: "C2"
    text: "reading_mode_tests::python_docstrings_render_but_plain_strings_do_not: module, class and function docstrings render; a string statement that is not the first statement does not."
    required: true
    manual: false
  - id: "C3"
    text: "reading_mode_tests::toggle_makes_read_only_and_restores_exactly: on sets read-only (a file already read-only stays so on exit), typed keys change nothing, off restores caret, scroll and the user's own folds."
    required: true
    manual: false
  - id: "C4"
    text: "reading_mode_tests::boilerplate_folds: a leading licence/header comment of 3+ rows and the first run of 3+ imports fold to their first row in Rust and Python, a fold the user opened while reading stays open, a 2-row import run does not fold. Files with a full syntax tree only: above the parse limit nothing folds (Known limit, follow-up T921). A fold opened during the debounce after an external edit may close on the rebuild (Known limit F25, follow-up T924)."
    required: true
    manual: false
  - id: "C5"
    text: "reading_mode_tests::rebuilds_on_external_edit_and_caps_large_files: a disk reload while reading rebuilds blocks and folds without leaving the mode; over 1 MiB or 2000 doc comments (and under the parse limit) renders only the visible ones; above the parse limit reading mode renders no doc comments and the status says why. Known limits: a viewport-filling block (F15) and repeated width changes (F17) in the visible-only reconciliation (follow-up T842); files above the parse limit (F18, F21-F23, follow-up T921)."
    required: true
    manual: false
  - id: "C6"
    text: "reading_mode_tests::unsupported_language_and_markdown_and_diff_do_nothing: the command is disabled with a reason in a Markdown file, a diff side and a peek editor, and a language with no doc-comment support folds nothing; a ```mermaid fence renders as a plain code block. Known limit: a language change without an edit doesn't rebuild (F24, follow-up T924)."
    required: true
    manual: false
  - id: "C7"
    text: "The command catalogue pins list editor.toggle_reading_mode and the l10n catalogue has its title."
    required: true
    manual: false
  - id: "C8"
    text: "The candidate carries none of T798's build/test changes (build_runner.rs, test_commands.rs, T798's spec); they land with T798 (review F11)."
    required: true
    manual: false
---

# Reading mode: a per-editor toggle that renders doc comments as Markdown in place, folds imports and licence headers, and makes the text read-only (Mac T1985)

# Reading mode: a per-editor toggle that renders doc comments as Markdown in place, folds boilerplate and makes the text read-only

Small, one lane. Survey result that shapes the card: `fe-markdown-view` has NO Mermaid support (`rg -i mermaid crates` finds only syntax-test fixtures), so Mermaid diagrams are out; a ```mermaid fence in a doc comment renders as a plain code block like any other. Do not add a diagram renderer.

## Behaviour
- Command `editor.toggle_reading_mode` (palette `Toggle Reading Mode`, View menu item, no default key; a tab-strip button is out of scope), per editor, not saved in layouts. A status item `Reading` while on; the tab shows nothing new. Closing the mode returns the editor exactly as it was (caret, scroll, folds: it remembers the folds it did not make and restores them).
- Read-only while on: `EditorView::set_read_only(true)` (`fe-gpui/src/view/host.rs`; it also ends a vim insert session). The previous read-only state is restored on exit (a file that was already read-only stays so). While on, typed keys do nothing and say so once in the status (`Reading mode: press <key> to edit`); vim motions, selection, copy, search and go-to-line still work.
- Doc comments render as rich Markdown in place: Rust `///`, `//!`, `/** ... */` and `/*! ... */` blocks, Python docstrings (a string statement that is the first statement of a module, class or function body: use the syntax tree), JS/TS `/** */`. Find them with the highlight capture `comment.documentation` (`fe-syntax/src/highlight.rs` lists it) where the grammar has it, and for Python by the string node's position; other languages get no rendering (list the supported language ids in a const; fall back to doing nothing, never guess). Strip the comment decoration to Markdown text (`///` and one space, ` * ` stars, quote delimiters and the docstring's common indent), then `fe_markdown::parse` and draw it with `fe_markdown_view::document_element` (`ElementOptions::default()` shows images as alt text, links go to a callback that opens like the Markdown preview's link handler, `markdown_preview.rs`), in the editor's font and theme as that preview does.
- In place: the comment's rows are hidden by folding them (`EditorModel::fold_rows`, `fe-editor/src/lib.rs`) and a `HostBlockKind::Reserve` block above the first row (the `peek.rs` pattern: the pane draws the widget over `reserved_blocks()`, clipped to `ReservedBlock::clip`) carries the rendered Markdown. Block height in rows: measure the element with `AvailableSpace` at the text width as `peek.rs` does and ceil to rows, re-measured on width change and font change; capped at 40 rows with an overflow `... more` that expands the block (no inner scrolling). Clicking the rendered block moves the caret to the comment's first row (and, with a modifier or double click, leaves reading mode there) so the user can find the source.
- Boilerplate folds: the file's leading licence/header comment block (the first comment block of the file when it is not a doc comment and is at least 3 rows, or contains `copyright`/`licen[cs]e`/`SPDX`) and the first contiguous run of import statements (`use` in Rust, `import`/`from .. import` in Python, `import`/`require` in JS/TS, by the syntax tree's node kinds; a run of 3+ rows) each fold to their first row. A fold the user opened by hand while reading stays open.
- Edits that arrive while reading (disk reload, agent change, LSP rename applied by another view) rebuild the blocks and folds from the new text without leaving the mode; a rebuild is debounced like the Markdown preview's `DELAY`, and a file over 1 MiB or with over 2,000 doc comments renders only the visible ones (a constant, tested).
- Not in diff views, the Markdown file itself (already has Toggle Preview), hex/image viewers, or a peek editor: the command is disabled there and says why.

## Files (all named; ask for more)
New: `crates/fe-workbench/src/reading_mode.rs`, `crates/fe-workbench/src/reading_mode_tests.rs` (headless: parse a Rust and a Python fixture string; assert the fold rows, block rows, the read-only toggle and its restore, the stripped Markdown text, and the unsupported language doing nothing). Edit: `crates/fe-workbench/src/lib.rs` (mod decls), `crates/fe-workbench/src/workbench_commands.rs`, `crates/fe-workbench/src/pane.rs` (the layer drawing, as peek does: read how `peek.rs` is attached), `crates/fe-workbench/l10n/en-US/commands.ftl`, `crates/fe-workbench/src/command_catalog_tests.rs` (command pins), and `crates/fe-keymap/keymaps/fastedit.toml` only if a View-menu entry needs the keymap file (check how `markdown.toggle_preview` is wired in the menus).

## Linux
Yes, headless GPUI tests only.

## Later (not here)
Mermaid diagrams (needs a renderer: a separate design card), Go/Java/C#/PHP doc comments, rendering `@param` tags as tables, a tab-strip button, saving the mode per file, a "reading" theme/typography, jumping between doc blocks with keys.

## Helium filing note

- Lent from the Mac as y151, the user's request (notebook cells NB1-NB3, test coverage COV1-COV3, reading mode).
- **Never touch crates/fe-workbench/src/lsp_consent*.rs** (Mac T1978 and T1701 own it).
- linux-ok: headless tests. The macOS gate runs when the batch lands on the Mac.
- Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Golden and pin tests: a new setting changes the settings schema/template goldens, settings_model.rs and the
  l10n files; a new command changes typed_command_ids_tests.rs and command_catalog_tests.rs; a new binding can
  break binding-count tests in fe-gpui. The lead pre-added the ones it knew of. If another golden or pin
  fails, widen your scope with `rgt task respec --scope` (it replaces the list, so pass the whole list) before
  you finish, and say why in the spec's Implementation notes.
- Workbench-wide settings reach live state only through workbench_root.rs reload_settings; per-editor fields
  ride EditorView::set_wrap_settings/apply_settings. If you need a file that's out of scope for that, respec first.
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if anything in the criteria can't be met as written.

## Known limits (person's decision, 12-13)

Two medium review findings on the visible-only reconciliation for large files are follow-up T842:
- **F15:** when a rendered block fills the whole viewport, the frame has no laid-out text rows, so the fallback includes off-screen comments.
- **F17:** the reconciliation budget accumulates across repeated width changes at the same top row and height.

## Known limit: files above the parse limit (person's decision, 12-14)

Review round 2 of the new chain found that the windowed parse added for F18 misreads source as documentation (F21, high), never renders a doc comment longer than the window (F22) and folds boilerplate only within the first 32 KiB (F23). The person decided T703 covers files with a full syntax tree only:
- Drop the windowed parse. Above the language's parse limit (about 7.5 MiB for Rust), reading mode still turns on and makes the text read-only, but it renders no doc comments and folds no boilerplate, and the status says why.
- C4 and C5 cover files with a full tree. C5's 1 MiB and 2000-comment cap still applies to files under the parse limit.
- F18, F21, F22 and F23 are follow-up T921.

## Known limits after review round 3 (12-15, the person's round rule)

Three medium findings are follow-up T924, under the person's rule that mediums after round 2 become follow-ups:
- **F24:** a language change without an edit doesn't rebuild (C6's "a language with no doc-comment support folds nothing" holds for the language the mode was built with).
- **F25:** a boilerplate fold opened during the debounce after an external edit closes again on the rebuild (C4's "a fold the user opened stays open" holds outside that window).
- **F26:** trailing whitespace is stripped from block comments and docstrings, so two-space Markdown hard line breaks don't render.

## Implementation notes

- Reused: the peek layer pattern (`peek::layer`; `reading_mode::layer` is drawn beside it in `Pane::render`),
  `markdown_preview::style` and `doc_path` (made `pub(crate)`), a `markdown_preview::line_reveal` factored out of
  the preview's link opening and shared with reading mode's link handler, `markdown_preview::DELAY`,
  `markdown_preview::is_markdown`, `pane_toolbar::shortcut` for the key named in the status note,
  `StatusBar::show_expiring`/`set_item`, `toast::show`. Tests reuse `tests::find_bar::{opened, run, draw}` and
  `tests::toasts`.
- Doc comments are found by tree node rather than the `comment.documentation` capture: Rust's capture only exists
  on the injected `rustdoc` layer (absent until that language loads) and JS/TS have none. The nodes taken are the
  ones the rustdoc injection takes. See the decision doc.
- Survey correction: `fe-markdown-view` does have Mermaid now (the `mermaid` feature, on in fe-workbench), but only
  `MarkdownView` draws diagrams; `document_element` keeps a ```mermaid fence as code, which C6 checks.
- Typed-key note: with vim on, shown on the first edit vim refuses (`E21`), since vim's keys are motions.
- Scope widened (respec): `l10n/en-US/status.ftl` (the status and toast text), `fe-keymap/menus/fastedit.toml`,
  `fe-keymap/l10n/en-US/keymap.ftl`, `fe-keymap/tests/l10n.rs` (the View menu item and its pin),
  `fe-keymap/tests/menu.rs` (listed in case a menu pin moved; unchanged), `markdown_preview.rs` (sharing style and
  link reveal), `workbench_chrome.rs` (`Workbench::split` hands a split copy, which copies the read-only flag, the
  editor's pre-reading state: `reading_mode::split_off`).
- `docs/user/src/reference/commands.md` (in scope by respec once T698 released it) is regenerated by
  `cargo run -p fastedit --example gen_user_docs`: one row for the new command, which the `user_docs_fresh` tests check.
- The modules are declared from `workbench_commands.rs` by `#[path]` (as `close_many` and `markdown_preview` are), not
  `lib.rs`, which T792 holds and the lead took out of scope. The tests are `workbench_commands::reading_mode_tests::*`.
- First review (khwxj7): F1 the first source row is covered (`fit`, after `diff_fold`'s first-row label); F2 the layer
  checks the view each frame, and the view keeps its buffer row; F3 a build that gave up resumes; F4 import runs are
  contiguous; F5 Python constant-string forms; F6 heading links; F7 vim's hint.
- Second review (4zwanf): F1 comments sharing a row with code have their own bytes covered; F6 headings are looked up
  in the whole of a large file; F9 only the first import run counts; F10 anyone else's scroll ends the hold.
- To share (F8, for a follow-up; `disk_sync_tests.rs` is out of scope and its helpers are private):
  `crates/fe-workbench/src/disk_sync_tests.rs:78 (batch)`, `:85 (rewrite)` and `:94 (changed)`, and
  `crates/fe-workbench/src/reading_mode_tests.rs:786 (changed_on_disk)`, all rewrite a file and hand over the watcher's batch.
  A `pub(crate)` `changed` in fe-workbench's `tests` support module would serve both.
- Third review (xgv0mv): F1 a `///` after code on its row starts a run and never joins one, so a run's fold hides only
  rows holding nothing but the comment (the struct-fields case is tested). F11 / C8: the T798 files were main's tip the
  finish rebased onto, not this branch's; `git diff main...HEAD` lists only this task's files.
- Fourth review (84e8ek): F12 a row with code after an import (`use c; fn f() {}`, `import c; f()`, JS/TS likewise)
  ends the import run a row before, and a header's block comment with code after its `*/` likewise; F13 the user's
  folds are anchored on entry and closed again on leaving even if opened while reading, and a rebuild doesn't fold
  over one; F14 a peek's invocation is refused before the reading check, so it can't leave the editor it peeks from;
  F15 a large file renders only the comments on rows the last frame laid out (`in_view`, also what a scroll is checked
  against), and its analysis is kept per buffer version so a scroll doesn't parse the file's comments again.
- Fifth review (97rsjn): F15 after each frame a large file's rendered comments are reconciled with those in view, more
  or fewer (a view made shorter drops them): in view is a row laid out, which a fold's hidden rows never are, or, once
  rendered, its block on screen, so rendering one can't push it out and back. A few builds at most per view top,
  height and user fold count, in case; the last frame of a hold reconciles too. F16 leaving restores folds with
  `restore_folds`, so no caret moves.
- Sixth review (9gcm05): F15 (a block filling the viewport) and F17 (the rebuild budget across width changes) are the
  person's Known limits in rev 9's C5, for follow-up T842; both disputed on that ground. The branch is rebased onto
  main (306 commits); `lib.rs` stays main's.
- Seventh review (q7x99y): F18 was first fixed by reading the window fe-syntax parses around the view; review h4y6k7
  found that misreads code (F21) and cuts long comments and import runs (F22, F23), so it was dropped (see the eighth
  review below). F19 the command's context is `editor || ImageViewer || HexViewer`, and a hex viewer, an
  image viewer and the viewer of a file too large to edit each get their own toast. F20 the C1 test has two `///`
  runs split by a code-only row. Swept `reading_mode.rs` for other full-tree paths: `parsed`'s callers (the build
  and its parse-ready check) and the heading lookup, which now uses the analysis made for the build.
- Eighth review (h4y6k7): by the person's decision of 12-14 (rev 10's Known limit), T703 covers files with a full
  syntax tree only. The windowed parse is gone (`analyse_window`, `analyse_part`, the window in the analysis key and
  the rebuild on a new window). `parsed` now tells a file over its language's parse limit apart (`Parsed::TooLong`):
  reading mode turns on and makes it read-only, renders and folds nothing, and the `Reading` status item says
  `Reading: too long to render doc comments` (tested at the end of the C5 test, with a header, an import run and doc
  comments in the file). F18, F21, F22 and F23 are follow-up T921, disputed on that ground. F19 and F20's fixes stay.
  Rebased onto main.
- Ninth review (e3yrfz): F24, F25 and F26 (mediums) are follow-up T924 under the person's round rule (rev 11's
  Known limits after review round 3); disputed on that ground, not fixed here. Rebased onto main.
