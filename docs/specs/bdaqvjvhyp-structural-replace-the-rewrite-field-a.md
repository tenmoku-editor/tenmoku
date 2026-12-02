---
task_uid: "01m7wj2zfwnms8g5bdaqvjvhyp"
task: "T714"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "`rewrite_field_shows_the_rewritten_text_under_each_match_as_an_added_row` passes"
    required: true
    manual: false
  - id: "C2"
    text: "`replace_all_rewrites_every_match_in_open_and_closed_files_with_counts_first` passes: swap `foo($A, $B)` to `bar($B, $A)` across 3 files, 1 open"
    required: true
    manual: false
  - id: "C3"
    text: "`open_files_get_one_undo_step_and_one_undo_restores_the_whole_file` passes"
    required: true
    manual: false
  - id: "C4"
    text: "`replace_one_match_and_replace_one_file_touch_only_those` pass"
    required: true
    manual: false
  - id: "C5"
    text: "`matches_whose_rewrite_would_break_the_syntax_are_flagged_skipped_and_named_in_the_outcome` passes"
    required: true
    manual: false
  - id: "C6"
    text: "`files_changed_since_the_scan_are_matched_again_and_never_edited_from_stale_ranges` passes (the structural MakeEdits re-parses the text it is given)"
    required: true
    manual: false
  - id: "C7"
    text: "`invalid_rewrite_template_shows_an_inline_error_and_disables_replace` passes"
    required: true
    manual: false
  - id: "C8"
    text: "`closed_files_keep_their_encoding_bom_and_line_endings` passes with a CRLF fixture"
    required: true
    manual: false
---

# Structural replace: the rewrite field, a rewritten preview row per match, Replace All and per-file and per-match Replace through MakeEdits with one undo step per file, flagged matches skipped (structural search SS9) (Mac T2022)

# Structural replace: the rewrite field, a rewritten preview row per match, Replace All and per-file and per-match Replace through MakeEdits with one undo step per file, flagged matches skipped (structural search SS9)

Design: the plan at /private/tmp/claude-501/-Users-daryl-code-fastedit/61585dba-8898-4006-bf18-ba245a480e31/scratchpad/structural-search-plan.md (copy its relevant sections into your reading; the plan is not in the repo, so each card restates what it needs). Do not widen --scope; if a file outside it is needed, stop and say so. Never run cargo builds beyond the crates named; gate tests affected crates only.

Implement `MakeEdits` (search_replace.rs ~86) for a structural replacer: `fn edits(&self, text: &str) -> Edits` parses `text` with the pattern's language, runs `Pattern::edits` (SS5) and returns the non-flagged edits in order (the flagged ones are reported through a shared counter the outcome message reads). Everything else (open buffers as one user transaction, closed files written beneath the root, refusing changed/binary files, skipped-file naming, counts-first confirmation) is the existing machinery: do not re-implement it. In search_replace.rs change only what the trait needs (add a way for the outcome to carry `flagged`); in the panel, wire the replace field to `Rewrite::compile` when Structural is on, preview rows from `MatchRow::rewritten`, and the Replace buttons/keys to build the structural `MakeEdits` instead of `Replacer`. Known limit stays: closed-file replacement cannot be undone from the UI. Add outcome message strings in search.ftl. Tests in the two new files; look at search_replace_tests.rs for the harness (open-file undo assertions) and reuse its helper pattern without editing that file.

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

## Implementation notes

- Decisions: docs/decisions/bdaqvjvhyp-structural-replace-the-rewrite-field-a-rewritten.md.
- Scope: the lead added crates/fe-syntax/src/parse_str.rs and
  crates/fe-syntax/tests/parse_str.rs (revision 3). `fe_structural::scan`
  panicked on any CRLF file in debug builds, as `parse_str` hands the raw text
  to `Text::new`, which refuses `\r`, so C8's fixture couldn't be scanned.
- `MakeEdits::edits` is as specified. The flagged count comes back per call
  (`MakeEdits::checked`) rather than through a shared counter, as one file is
  matched more than once when it's open in two windows or opens meanwhile.
- T713 F7 and F8 are fixed by dropping the disk count: nothing is read or
  parsed apart from the scan, so there is no time between the two for the disk
  to change in. `a_dirty_file_no_glob_can_name_takes_none_of_the_scans_limit`
  covers a file with more matches than the limit, one over the scan's size
  limit and an excluded one.
- Reused: `search_replace::replace` with its open and closed paths,
  `ToggleButton`, `field`, the panel's rows and `click_line`, the diff's added
  fill, `first_line` and `lines_past_first`. Extended: `MakeEdits`, `Outcome`,
  `ResultRow`, `MatchedFile` (wrapped by `ScannedFile`, as
  structural_search_tests.rs builds it whole). Factored out of T713's code:
  `more_lines_text`, `inline_error`, `run_after_debounce`.
- Review round 1: F1, Replace needs the template's own finished results, so
  the debounce disables it, and `:Replace` scans before it asks; F2, a match is
  told by its whole text; F3, flagged matches are matched again before a
  Replace gives up on them. Dismissed files also stay out of the rescans a
  template's edits make, which the same rescans would have undone.
- To share: the test helpers of `structural_replace_tests.rs` are like
  `structural_search_tests.rs`'s and `search_replace_tests.rs`'s private ones,
  which the card says not to edit.
- `shown_rows` leaves the rewrite rows out (`rewrites_shown` has them): a new
  `ShownRow` would break search_replace_tests.rs's exhaustive match.
