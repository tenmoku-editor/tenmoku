---
task_uid: "01m7wj2yfazzhk7a6bhp16a1jq"
task: "T713"
rev: 3
type: "feature"
complexity: "l"
criteria:
  - id: "C1"
    text: "`structural_toggle_turns_regex_and_whole_word_off_and_back` passes and `structural_toggle_is_a_command_search_toggle_structural` passes (command catalogue + search.ftl entry)"
    required: true
    manual: false
  - id: "C2"
    text: "`language_chip_defaults_to_the_active_editors_language_and_the_picker_lists_language_names` passes"
    required: true
    manual: false
  - id: "C3"
    text: "`structural_search_lists_matches_grouped_by_file_with_the_first_line_highlighted` passes: results for `$X.unwrap()` over a tempdir project"
    required: true
    manual: false
  - id: "C4"
    text: "`typing_a_new_pattern_cancels_the_running_scan_and_ignores_stale_batches` passes (the generation rule of the existing panel)"
    required: true
    manual: false
  - id: "C5"
    text: "`a_pattern_that_does_not_parse_shows_an_inline_error_under_the_field_and_clears_the_results` passes"
    required: true
    manual: false
  - id: "C6"
    text: "`dirty_open_buffers_are_matched_from_memory_not_from_disk` passes"
    required: true
    manual: false
  - id: "C7"
    text: "`turning_structural_off_restores_the_ordinary_text_search_results_for_the_same_query` passes"
    required: true
    manual: false
  - id: "C8"
    text: "the existing tests in crates/fe-workbench/src/search_*_tests.rs and tests/find_replace_interrupted.rs still pass"
    required: true
    manual: false
---

# Search panel: a Structural toggle with a language chip, the pattern as code, an inline pattern error, and a match list streamed by fe-structural (structural search SS8) (Mac T2021)

# Search panel: a Structural toggle with a language chip, the pattern as code, an inline pattern error, and a match list streamed by fe-structural (structural search SS8)

Design: the plan at /private/tmp/claude-501/-Users-daryl-code-fastedit/61585dba-8898-4006-bf18-ba245a480e31/scratchpad/structural-search-plan.md (copy its relevant sections into your reading; the plan is not in the repo, so each card restates what it needs). Do not widen --scope; if a file outside it is needed, stop and say so. Never run cargo builds beyond the crates named; gate tests affected crates only.

Add the mode, not a new panel. Read search_panel.rs: `SearchOption` (Regex, MatchCase, WholeWord), `regex`, the toolbar toggles (~2270), `SearchOp`/`SearchCommands` (~2522, add `ToggleStructural` and the `search.toggle_structural` id; no default binding), the run/generation logic and `ResultRow`. Put the new state and view helpers in new `structural_search.rs` (StructuralState: enabled, language name, compiled `Result<Pattern, PatternError>`, error text) so search_panel.rs only gets small hooks; fe-workbench gets `fe-structural` as a dependency. Behaviour per the plan's UX: toggle exclusive with Regex and Whole Word; pattern field accepts multiple lines (Shift-Enter) and the `where` section; language chip (menu of `fe_syntax::language_names()`, default from the active editor's language, else rust); a debounce of 150 ms before a structural run; results use fe-structural `scan` (SS7) streamed into the same grouped tree, each row a match (first line with the match range highlighted, `+N lines` for multiline) rather than a line; a dirty open buffer is matched from its snapshot using `find_in_text`, as the panel treats open files today (follow how it excludes the file from disk search: `search_excluding`-like). Pattern errors render under the field as a text row (tr! key in search.ftl, l10n-allow entries as the file's pattern requires). No rewrite or apply here (SS9). Tests: unit tests in the new structural_search_tests.rs declared from lib.rs, one integration file tests/structural_search_panel.rs for the panel flow on the gpui test platform. A ready-card overlap exists on lib.rs and l10n-allow.toml: keep those edits to the minimum lines.

## Helium filing note

- Lent from the Mac as y153, the user's request (structural search SS1-SS9 on a user-approved design: one
  language per search, injected languages skipped, `inside` the only relational rule; user docs help 1-2).
- linux-ok: headless tests. The macOS gate runs when the batch lands on the Mac.
- Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Windows: imports and helpers that only `#[cfg(unix)]` tests use go under `#[cfg(unix)]` too, or Windows Clippy
  fails with -D warnings (Mac T2028). Linux gates can't catch this.
- Golden and pin tests: a new command changes typed_command_ids_tests.rs and command_catalog_tests.rs; a new
  setting changes the settings schema/template goldens, settings_model.rs and the l10n files; a new binding can
  break binding-count tests in fe-gpui. If one fails that isn't in scope, widen it with `rgt task respec --scope`
  (it replaces the list, so pass the whole list) before you finish, and say why in the spec's Implementation notes.
- Criteria tests need full cargo test paths (`module::tests::name`, or `fe-x::binary name` for an integration
  test whose name exists in several binaries).
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if anything in the criteria can't be met as
  written. Run rgt finish once, and wait for its result before you report.
- The new `search.toggle_structural` command: the lead pre-added typed_command_ids_tests.rs and command_catalog_tests.rs to your scope. Keep lib.rs and l10n-allow.toml edits to the minimum lines.

## Implementation notes

- **Where it lives.** `structural_search.rs` is a child module of `search_panel.rs` (`#[path]`, as `search_replace.rs` is), so it reads the panel's fields without widening their visibility; lib.rs only declares `structural_search_tests` (two lines). search_panel.rs gets the hooks: `SearchOption::Structural`, `SearchOp::ToggleStructural` and the `search.toggle_structural` registry entry (no default binding), `run()` dispatching to `run_structural`, the Regex/Whole Word exclusivity in `toggle()`, `query_field`/`pattern_error`/`language_menu` in the render, `more_lines_label` on a match row, and `replace_offered()` hiding replace while Structural is on.
- **Reused.** The run's generation, `RunCancel`, `restart`, `append` and `finished`; the streaming loop is factored out of `run` into `stream_results`, generic over the batch, so text and structural runs share it. Match rows are ordinary `FileMatches`/`LineMatch`es, so the grouped list and tree, collapse, dismiss, open-at-match and the counts work unchanged; a line's preview is read again with the panel's `read_line` on the window's `FsHost` (`OpenRead::NoFollow`), and a BOM'd first line goes through `drop_bom`. The include/exclude parse is factored into `globs()`. The language chip's menu is kiln-ui's `PopupMenu` (focus-taking, as the project panel's New menu), its labels `status_bar::language_label`; the pattern field is an `EditorView` over a path-less buffer as the chat composer and commit box are (no gutter, vim off, soft wrap), highlighted by `set_language`.
- **The pattern field.** kiln-ui's `TextInput` is single-line (it keeps only an insert's first line and shapes its text as one line), so the pattern is an editor: "the pattern as code". Enter is `editor.newline` in the editor context, so Enter adds a line as Shift-Enter does (Shift-Enter has no binding in a plain editor and falls through to the editor's typing). The run is live (150 ms after the last edit), so nothing needs Enter to submit. Turning Structural on copies the query's text in; off copies the pattern back (a multi-line pattern shows flattened in the query field).
- **Pattern errors** are localized per `PatternErrorKind` in search.ftl (`workbench-search-pattern-*`), with the line and column (from 1, columns in chars) worked out from the error's byte offset. The command title `command-search-toggle_structural` is in search.ftl too, as commands.ftl isn't in scope; the l10n checks find keys in every resource.
- **Scope widened.** `docs/user/src/reference/commands.md` was respecced into scope: the new command fails `fastedit::user_docs_fresh` (`every_command_in_the_catalog_has_a_row`, `reference_pages_are_up_to_date`) until `cargo run -p fastedit --example gen_user_docs` adds its row (one line, no default keys). The respec waited for T698's claim on that file to clear.
- **Copies to share (follow-ups).**
  - `workbenches` (structural_search.rs:826) repeats `search_replace.rs:977` `workbenches` word for word (private there; search_replace.rs isn't in scope) and plugin_log.rs:216's inline one; a `pub(crate)` one in workbench.rs would serve all three.
  - The test helper `remote_window` (structural_search_tests.rs) is a fourth workbench-on-an-ssh-location-over-local-hosts opener, after tests/remote_no_ai.rs:35 `opened`, tests/remote_pty_window.rs:71 `opened` and tests/terminal_profiles.rs:1016 `opened_remote`; a shared one belongs in tests/mod.rs (not in scope).
  - `languages()` (structural_search.rs) repeats the label sort in `LanguagePicker::new` (language_picker.rs:57-61).
  - `from_memory`'s line/column walk and `first_line`/`lines_past_first` restate fe-structural's private `scan::rows` (scan.rs:448-500): a `pub fn rows(source, &[Match]) -> Vec<MatchRow>` in fe-structural would let the panel use one.
- **Known limits.**
  - `ScanOptions::wasm` stays false: fe-syntax doesn't say which languages are WebAssembly grammars.
  - The scan reads this machine's files (fe-structural has no host), so a remote window's structural search reads nothing and says so in the status line (`workbench-search-structural-remote`); running it through the host needs a structural search on fe-host's `SearchHost`.
  - A dirty buffer whose file isn't on disk isn't matched, as the scan wouldn't take a file that isn't there; nor is one whose file name isn't UTF-8, which has no language by path (fe-syntax reads names as UTF-8), so the scan doesn't take it either.
- **Review round 1.**
  - F1: `in_remote_window` stops a remote window's run with a notice; `dirty_buffers` takes only local windows' editors.
  - F2/F3: `scan_project` first walks with the panel's globs (fe-project's public `walk_files`) to find which dirty buffers' files the scan would take, pruned to them by excluding everything else ahead of the panel's own excludes (`*`, then `!/dir` and `!/dir/file` for each), so it lists only their folders. Only those are matched from memory, against `max_matches`, cut there as the scan cuts a file; then every dirty buffer's file is added to the scan's excludes (`literal_glob`, escaped and anchored), and the scan gets what's left of the limit, so its matches in them neither show nor count. `PathFilter::takes` is private to fe-project, and fe-structural's `scan` takes no paths to skip, so the filter is how both are done in scope.
  - F4: the editor's `editor.move_down` binding runs before a key's listeners, so `on_query_key` never saw Down in the pattern and Down never left it. The field's wrapper now takes `editor.move_down` in its capture phase on the pattern's last line (each caret on it) and moves to the results, as Down does in the text query.
  - F5: `slashed` is gone; rows use fe-project's `relative_path`.
- **Review round 2.**
  - F4: `down_leaves_field` asks the editor's display map (`row_for_offset` against `row_count`), so Down walks a soft-wrapped last line's rows before it moves to the results.
  - F6: a dirty buffer under a folder whose name isn't UTF-8 is kept and matched by its path as it is (`Dirty::rel_path`). The eligibility walk compares paths, not strings, and is pruned past such a folder to everything under the last folder above it that a glob can spell (`!/**` at the root). No glob names its file for the scan's excludes, so its matches on disk are dropped as they come; the scan's limit is raised by as many as the file holds on disk now (`disk_matches`), and the room left is enforced in the sink, cutting a file as the scan does.
