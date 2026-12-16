---
task_uid: "01m9wxzky6f4ehhb432kf93afj"
task: "T922"
rev: 6
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-gpui test toggle_switches_modes passes: diff.toggle_syntax and a click on the Syntax segment both switch to Syntax; again restores the line diff's words"
    required: true
    manual: false
  - id: "C2"
    text: "fe-gpui test wrapped_block_highlights_only_the_wrapper passes: highlights on the right are exactly if, ok, { and }; the re-indented rows have no row tint and no glyph and sit across from their originals"
    required: true
    manual: false
  - id: "C3"
    text: "fe-gpui test split_arguments_read_formatting_only passes: the hunk header reads Formatting only and no row is tinted"
    required: true
    manual: false
  - id: "C4"
    text: "fe-gpui tests no_language_falls_back_with_a_message and edit_redoes_the_syntax_diff pass"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-gpui passes with the existing diff_view_* and diff_fold tests unchanged; docs/user/src/reference/commands.md lists diff.toggle_syntax (drift check passes)"
    required: true
    manual: false
---

# Diff views get a Lines | Syntax switch: Syntax highlights only the tokens that changed, lines up rows by shared tokens, leaves re-indented rows untinted and labels layout-only hunks Formatting only (Mac T2428)

# Diff view Syntax mode: a Lines | Syntax switch that highlights only the tokens that changed

Part 6 of the syntax-aware diff (design-structural-diff.md), the one the user
sees. Every `DiffView` tab (Git changes, Compare with Saved, Compare files, a
History commit, a local history version, an agent lane diff) gets a **Lines |
Syntax** segmented control in its header and a `diff.toggle_syntax` command
("Toggle Syntax-Aware Diff"). In Syntax mode the hunks are the same as in Lines
mode, but inside them only novel tokens are highlighted, rows line up by the
tokens they share, rows whose tokens all match are untinted and have no `−`/`+`
glyph, and a hunk with only layout changes reads **Formatting only**. When the
syntax diff can't be done the line diff stays and the header says why.

## What to build

New submodule `crates/fe-gpui/src/diff_view/syntax.rs` (as `diff_view/inline.rs`
is) and changes in `diff_view.rs`:

- **State**: `syntax: bool` on `DiffView`, starting false (sd-07 adds the
  setting); `set_syntax(bool, cx)` and `is_syntax()`; command `TOGGLE_SYNTAX =
  "diff.toggle_syntax"` in `registry()` and `on_run_command`.
- **Header**: a kiln-ui `SegmentedControl` (`kiln/crates/kiln-ui/src/segmented.rs`,
  through `fe_ui`) named "Diff mode", segments "Lines" and "Syntax", left of
  `change_buttons`; its `on_change` calls `set_syntax`.
- **Job**: in Syntax mode, after `land` shows a line diff, start
  `cx.background_spawn` of `fe_structural::diff::syntax_diff` then
  `fe_structural::diff::align` (with `self.diff.hunks()` as the line hunks) for
  the same texts and versions; the language is the right side's
  (`EditorView::chosen_language`, then `fe_syntax::language_by_name`), `None`
  being `Fallback::NoLanguage`. `out_of_time` is a 2 s deadline. A new diff (the
  versions moved on) or switching to Lines drops the task (latest wins, as
  `sync_diff`'s `diffing` task is). Switching to Syntax with a line diff shown
  starts the job at once.
- **Landing** (`syntax.rs`): for each hunk `set_alignment(ix, Some(rows))`
  (sd-05) on `self.diff`; `Words` for each side from `novel` (rows with a novel
  token get its spans; no `whole` rows: an unpaired row's novel tokens are
  highlighted, not the whole row); `DiffTints::rows` become the rows in
  `novel_rows` plus unpaired rows that hold any novel token; row changes and
  gutter glyphs (`row_changes`, `Glyph`) only for those rows. Then
  `show_blocks` and `refold` as `land` does. Switching back to Lines restores the
  line diff's alignment (`set_alignment(ix, None)`), words and tints.
- **Formatting only**: in `crates/fe-gpui/src/diff_fold.rs` `hunk_header`
  (line 614), a `layout_only` hunk's header is `gpui-diff-hunk-formatting`
  ("{ $symbol } · Formatting only", or "Formatting only" with no symbol).
- **Fallback**: a `Fallback` keeps the line diff and sets a header message,
  `gpui-diff-syntax-unavailable` with a reason (`no-language`, `too-large`,
  `parse-failed`, `too-many-errors`, `too-complex`, `timed-out`), resolved in the
  locale drawn as `Said` is. The segmented control stays on Syntax.
- Inline mode (`diff.toggle_inline`) keeps working in Syntax mode: the removed
  block's words come from the left side's `Words`, as now.

## Files

- `crates/fe-gpui/Cargo.toml` (adds `fe-structural.workspace = true`), `Cargo.lock`
- `crates/fe-gpui/src/diff_view.rs`
- `crates/fe-gpui/src/diff_view/syntax.rs` (new)
- `crates/fe-gpui/src/diff_fold.rs`
- `crates/fe-gpui/src/diff_view_syntax_tests.rs` (new, declared from
  `diff_view.rs` with `#[path]` as `diff_view_words_tests.rs` is)
- `crates/fe-gpui/l10n/en-US/diff.ftl`, `crates/fe-gpui/l10n/en-US/fe-gpui.ftl`
  (`command-diff-toggle_syntax`)
- `docs/user/src/reference/commands.md` (the generated row; its drift check)

## Precedent

T546 (e26ce867b): a per-view DiffView mode with a command and its own submodule
(`diff_view/inline.rs`) and tests. T380 (6e8b74bc4): hunk header rows in
`diff_fold.rs`.

## Reuse

- `SegmentedControl` (kiln-ui), not a hand-built toggle.
- `Words`, `DiffTints`, `row_changes`, `Glyph`, `Said`, `show_blocks`, `refold`
  as they are: Syntax mode fills them differently, it doesn't draw differently.
- sd-05's `TextDiff::set_alignment` for fillers; sd-03's `align`; sd-02's
  `syntax_diff`. No row splitting or token matching in fe-gpui.

## Tests (`crates/fe-gpui/src/diff_view_syntax_tests.rs`)

GPUI `TestAppContext` windows as `diff_view_words_tests.rs` builds them, Rust:

- `toggle_switches_modes`: `diff.toggle_syntax` and a click on the "Syntax"
  segment both set `is_syntax()`; again goes back to Lines with the line diff's
  words restored.
- `wrapped_block_highlights_only_the_wrapper`: a 5-row block wrapped in `if ok {}`:
  in Syntax mode the right side's highlights are exactly `if`, `ok`, `{` and `}`;
  the five re-indented rows have no row tint and no glyph; the left side's rows
  sit across from their copies (screen rows equal).
- `split_arguments_read_formatting_only`: one call split across rows: the hunk
  header reads "Formatting only"; no row tinted on either side.
- `no_language_falls_back_with_a_message`: a `.txt` pair in Syntax mode shows the
  line diff's words and the header message for no language.
- `edit_redoes_the_syntax_diff`: typing in the right side redoes it; the result
  for the old version is dropped (highlights match the new text).

`cargo nextest run -p fe-gpui` passes with the existing `diff_view_*` and
`diff_fold_tests` unchanged.

## Helium lead note (12-15)

`docs/user/src/reference/commands.md` is out of the starting scope: T703 holds it, and T702 has it next. Build and test everything else first. When T703 (and T702, if it has taken the page) has landed, respec to add `docs/user/src/reference/commands.md` back (`rgt task respec --scope` replaces the whole list, so pass the full scope), run `cargo run -p fastedit --example gen_user_docs`, commit the generated row, and finish. If the respec is refused for a live claim, block with a note naming the holder.

## Implementation notes

- Reused: kiln-ui `SegmentedControl` (header switch), `Words`, `DiffTints`,
  `row_changes`/`RowChange`, `Glyph`, `show_blocks`/`refold` as they are;
  fe-structural's `syntax_diff` and `align`; fe-editor's
  `TextDiff::set_alignment`. No row splitting or token matching in fe-gpui:
  `diff_view/syntax.rs` only cuts each novel byte range to the rows it's on
  for `Words::spans`.
- `DiffView::land` and Syntax mode share one painter, `paint_sides` (tints,
  words, row changes). The line diff's words are kept (`line_words`) so
  Lines restores them without re-diffing.
- Glyphs now follow each side's tinted rows (`DiffTints::rows`) rather than
  the hunks: in Lines mode those are the hunks' rows, so nothing changes
  there; in Syntax mode they're the rows with a novel token.
- A syntax diff is dropped when the line diff it's of goes (`sync_diff`
  starting a new one), when Lines is chosen, and on landing unless the
  versions still match. It's also redone when the right side's language
  changes (`sync_syntax_language`, on render).
- `Formatting only` is two messages, `gpui-diff-hunk-formatting` (with the
  symbols) and `gpui-diff-formatting-only` (none), as the count's are.
- In Syntax mode a side's row changes are its rows with a novel token
  (added where the other side has no rows in the hunk, else modified), and a
  deletion at a hunk the side has no rows in when the other side has a
  novel token.
- Inline Syntax mode (review F1): `inline::with_left_blocks` (respecced into
  scope) now also cuts a removed block where its rows go from tinted to not,
  so a row whose tokens all match is drawn with no band and no `−` (the glyph
  pass marks only `DiffRemoved` blocks); its novel tokens stay highlighted.
  Lines mode tints every removed row, so it's unchanged there. The bandless
  block is a new `Tint::DiffUnchanged` (fe-editor `decorations.rs`), which
  the painter's `diff_color` gives a transparent row band (review round 2
  F1: `Tint::Muted` painted a 15% band).
- The header shows navigation's message and the syntax fallback reason
  together (`gpui-diff-status-and-syntax`), so wrapping doesn't hide why the
  line diff shows (review F2).
- Follow-up (review F3): `diff_view_syntax_tests.rs` copies test helpers that
  exist privately in other test files, which C5 keeps unchanged. They should
  move to one shared diff-view test-support module:
  - the diff fixture `diff_view` (`diff_view_syntax_tests.rs:70`) copies
    `diff_view_words_tests.rs:23`, `diff_view_tests.rs:26` and `diff_fold_tests.rs:39`;
  - `side` (`diff_view_syntax_tests.rs:106`) copies
    `diff_view_words_tests.rs:43`, `diff_view_tests.rs:57` and `diff_fold_tests.rs:78`;
  - `words` (`diff_view_syntax_tests.rs:111`) copies
    `diff_view_words_tests.rs:52`;
  - `tinted` (`diff_view_syntax_tests.rs:122`) copies `tints` at
    `diff_view_tests.rs:94`;
  - `row_y` (`diff_view_syntax_tests.rs:137`) copies `diff_view_tests.rs:81`
    and `diff_fold_tests.rs:117`;
  - `dispatch` (`diff_view_syntax_tests.rs:99`) copies
    `diff_view_tests.rs:332` and `diff_fold_tests.rs:157`.
