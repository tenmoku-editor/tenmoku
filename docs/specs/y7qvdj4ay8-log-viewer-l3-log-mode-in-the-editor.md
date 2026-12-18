---
task_uid: "01ma2n5jcxabzydjy7qvdj4ay8"
task: "T2556"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "tests::log_mode: a .log file opens styled, and a Plain Text file under a logs directory enters log mode by name. Known limit, carried to follow-up T2581 (fe-gpui shown-slice decoration queries): a row scrolled right past its first 64 KiB, and rows after a fold hiding more than MAX_CALL_ROWS rows, stay plain until T2581 lands; this criterion does not cover them"
    required: true
    manual: false
  - id: "C2"
    text: "tests::log_mode: a Plain Text log is detected by content off the UI thread; a .rs file isn't"
    required: true
    manual: false
  - id: "C3"
    text: "tests::log_mode: log.toggle_log_mode clears and restores the decorations"
    required: true
    manual: false
  - id: "C4"
    text: "tests::log_mode: styling a frame of 60 rows stays under 2 ms"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-workbench and cargo nextest run -p fastedit --test user_docs_fresh pass"
    required: true
    manual: false
---

# Log viewer L3: log mode in the editor: entry by name, by logs directory and by content, log.toggle_log_mode, level colours and the log key context

# Log viewer L3: log mode in the editor

Card L3 of the approved log viewer design, docs/decisions/ywp7wcc7qq-log-viewer.md. Read §6 and §2 (the styler interface), and §9's L3 row: that row's scope and criteria are this card's.

## Change

`log_mode.rs` with the `DecorationProvider`; entry by name (the listed extensions and names, and Plain Text files under a `log` or `logs` directory, Q4) and by content (off the UI thread, `REST` as csv_table does); the `log.toggle_log_mode` command; entry colours for error and warning; and the `log` key-context flag.

## The user's rulings (12-17)

The record docs/decisions/ywp7wcc7qq-log-viewer.md (T2550, landed at f04a0066c) is approved as proposed, with its proposed answers:
- Q1: the `log.*` names are aliases of existing theme colours.
- Q2: v1 has no folds in the read-only viewer, as the record says. Viewer folding is undecided and has no card.
- Q3: lnav-installed formats (`~/.lnav/formats/installed/`) are read by default.
- Q4: Plain Text files under a `log` or `logs` directory enter log mode by name.

## Notes from §9

- Every new test goes in a new file. New `src/` test files are declared from an existing test module (`tests/mod.rs`, or a `#[cfg(test)] mod` line in `file_viewer.rs`).
- A new command shifts the command counts in fe-workbench's catalogue tests, and possibly in fe-gpui and fe-editor tests outside this scope: block and ask for scope rather than copy around it.
- A new crate's `Cargo.lock` entry follows the workspace version after each rebase.
- Reuse what the record names (`Spinner`, `Picker`, `Highlight::from_capture`, `DecorationProvider`, the csv_table `REST` pattern, `FsHost`); don't write parallel versions.

## Implementation notes

- **Reused.** fe-editor's `DecorationProvider` and `DecorationKind::Foreground` (no new decoration kind); fe-logstyle's `Styler`, `detect`, `sample_lines`, `StyleCache`, `RowKey`, `Budget`, `slice_window` and `long_row_facts` (no styling, caching or budgeting of its own); csv_table's `REST` (imported, not copied); `EditorView::set_key_context_flag` for the `log` flag; the tests' `reassigned_underline::{workbench, open, settle, write}` and `tests::run_command_in`.
- **Same shape as two others, not shared.** `log_mode.rs`'s per-window `Windows` global, `adopt` and `follow`/`landed` with a resting background task follow `csv_table.rs` (`Windows` at csv_table.rs:235, `adopt` at :263, `follow` at :302), and the provider swap a split copies (`issued`) follows `lane_marks.rs` (`attach` at lane_marks.rs:114) and `spell_squiggles.rs` (`attach_spell_squiggles` at :468). A shared "follow each open editor, rest, work in the background, land" helper in fe-workbench would serve all of them; csv_table.rs, lane_marks.rs and spell_squiggles.rs are outside this card's scope, so it's a follow-up.
- **Asking for another frame.** A provider is called in paint with no context, so `LogStyles` holds an `async_channel` sender; a call that ran out of budget sends, and a task per editor notifies it, which draws again and styles the next rows. A call styles at most 1024 rows (`MAX_CALL_ROWS`), a quarter of `StyleCache::MAX_ROWS`, so a call over a whole file (vim's substitute preview) can't thrash the cache and ask for frames forever.
- **Entry.** By name: `*.log`, `*.log.<anything>`, `*.out`, `syslog`, `messages`, and any file with a `log` or `logs` directory among its ancestors, in any case (so `~/Library/Logs` too), if its language is Plain Text; never a file whose last extension is `.gz`, `.bz2`, `.xz`, `.zst`, `.zip`, `.lz4` or `.z`, under a log directory too (r1 F6). By content: other Plain Text files and JSON files named `.jsonl`, `.ndjson` or `.jsonlines`. Until L2's catalogue lands, a file entering by content is a log only as JSON lines or logfmt (fe-logstyle's rule). A file with another language never enters but by the toggle.
- **Toggle.** Off clears the styler and the flag, and stays off through edits; on enters as by name (so at least the generic layer), in any file. It flips what was asked for last (`Slot::is_on`: entering by name or forced, or a styler found by content), not what has landed, so a second toggle within the rest undoes the first (r1 F3). The toggle's off or forced-on comes before any styler that has landed, and is carried out at once even while the editor's language loads (r2 F3); only an editor the toggle hasn't touched waits for the load to know its entry. Not remembered per file yet: that's L9's `log_formats`.
- **Searches end** (r1 F4): a search is dropped while the editor's language loads, and `landed` clears the search before refusing a result for an entry the editor no longer has, so a refused search never stands in for the next one. The race itself (a search landing mid-load) can't be ordered in a gpui test, so `a_search_refused_as_it_lands_is_over` lands a refused result through a test hook (`log_mode::land_refused`); it fails with the old order.
- **Long-row windows** (r1 F2) are put on char boundaries once, before the cache key, the read and the decorations, so a token and an error row's fill keep their offsets when the margin starts inside a character.
- **C4.** Unoptimised, regex-automata styles a typical 230-byte row in ~30 µs and a token-dense 8 KiB row in ~3 ms, so a debug frame may not fit 60 rows. In debug the test checks each frame stopped at the budget (rows styled ≤ the budget's worth plus the one it was on) and that the frames it asks for style all 60; optimised, it checks one frame styles all 60 afresh in under 2 ms and asks for no other, as fe-logstyle's own timing tests do. That branch is run in a release-derived profile for the hand-in (r1 F5; the result is in the criteria's manual evidence). A second test checks a frame over budget asks for another and the next frames style the rest.
- **The palette test** lives in `tests/log_mode.rs` (r1 F7), using `command_catalog_tests`' `opened`, `listed` and `draw`, now `pub(crate)`.
- **No log.ftl.** L3 shows no text of its own besides the command title (commands.ftl); the status item and its strings are L9's.
- **Diff views** (rev 2 r1 F2): both sides of every diff view are followed too (`followed_editors`), since `Workbench::active_editor` gives the toggle either side and the working side's model is split from its tab's, carrying the tab's provider, which the `issued` swap replaces. A side with no path of its own (Compare with Saved's saved text, a revision) is named by the other side's path for entry by name, so a `.log`'s saved side is a log too. Each side toggles on its own (`each_side_of_a_diff_toggles_on_its_own`).
- **F1 (r1) carried to T2581**, by the lead's ruling (option a); codex flagged it again at r2 as not fixed in this snapshot, as expected, since the fix lives in fe-gpui. fe-gpui asks providers for decorations over the frame's whole unwrapped rows (`crates/fe-gpui/src/element.rs:2039`, `element/decorations.rs:220`: `first.start..last.end`), not the slices shown, and a provider sees neither horizontal scroll nor folds. T2581 makes those queries per shown slice (`RowLayout::shown()`). Until it lands, two known limits: a row over `CAP` is styled only over its first `MAX_LONG_WINDOW` (64 KiB) of the range asked, so a row scrolled past 64 KiB stays plain; and rows after a fold hiding more than `MAX_CALL_ROWS` (1024) rows in a frame stay plain.
