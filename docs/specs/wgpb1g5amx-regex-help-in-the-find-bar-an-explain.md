---
task_uid: "01m8teamrc1g8bdcwgpb1g5amx"
task: "T2323"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-vim test regex_explain passes: parts and spans of (\\d{4})-(\\d\\d), (?P\u003cyear\u003e\\d+)|x*?, [^a-z\\s]+$, (?i)foo\\b and \\p{Greek}. are as listed; every AST kind the spec lists gets a non-empty sentence; (ab and a{2,1} give Located errors whose spans point at the open group and the bad repetition"
    required: true
    manual: false
  - id: "C2"
    text: "fe-vim test regex_explain passes for groups_at: on 2024-12 with (\\d{4})-(\\d\\d) it gives $1 = 0..4 and $2 = 5..7, and an optional group that didn't match is None"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test tests::find_regex_help passes: with Regex on and (\\d{4})-(\\d\\d) typed, Explain shows the parts' rows; typing (ab shows the error with its span underlined while the count keeps its error; Regex off hides Explain and the preview"
    required: true
    manual: false
  - id: "C4"
    text: "fe-workbench test tests::find_regex_help passes: with the replace row shown and $2/$1 typed, the preview on the current match 2024-12 reads 2024-12 → 12/2024 with $1 = \"2024\" and $2 = \"12\"; $3 is flagged in the warning colour; Find Next moves the preview to the next match"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-vim -p fe-workbench passes with tests::find_bar, tests::find_bar_b3 and find_replace_tests unchanged; cargo clippy -p fe-vim -p fe-workbench --all-targets passes"
    required: true
    manual: false
---

# Regex help in the find bar: an Explain row listing each part of the pattern in plain words, an invalid pattern's error with its span underlined, and a replace preview of the current match with its capture groups ($1 = "2024") and missing groups flagged

# Regex help in the find bar: the pattern explained, its error pointed at, the current match's groups and replacement previewed

User request (2026-12-02): "Regex helper in find: live matches as you type the
pattern, an explanation of the pattern parts, capture groups shown in the
replace preview."

## What's there (main @ 8b7bf59b5)

- **Live matches already work.** Each change to the find bar's query or an
  option builds a `Pattern` (`fe_vim::search::Pattern::from_query`, the
  `regex` crate's syntax when Regex is on), and the editor highlights and
  counts its matches (`crates/fe-workbench/src/find_bar.rs`,
  `crates/fe-gpui/src/view/find.rs`). An invalid regex shows `regex`'s
  first message line in the error colour, without a position.
- Replace with Regex on expands `$1`, `${name}`, `$0`/`$&`, `$$`, `\n`,
  `\t` (`fe_vim::search::replace::Replacement::parse`, VS Code's rules). A
  group the pattern lacks expands to nothing, silently.
  `Pattern::replacement_at(text, range, with)` expands one match.
- fe-vim already depends on `regex-syntax` 0.8, whose `ast::parse::Parser`
  gives a span-carrying AST and positioned errors.

## Change

### fe-vim: `search::explain`

New `crates/fe-vim/src/search/explain.rs`, declared from `search.rs`:

- `explain(pattern: &str) -> Result<Vec<Part>, Located>` parses with
  `regex_syntax::ast::parse::Parser`. A `Part` is `{ span: Range<usize>
  (bytes of the pattern), depth: u32, group: Option<Group>, text: String }`,
  in pattern order, nested by group depth. Its text is one plain sentence
  from fe-vim's `l10n/en-US/vim.ftl`. Cover the syntax the find bar takes:
  literals, `.`, classes (`\d`, `\w`, `\s`, their negations, `[a-z]`,
  `[^…]`, Unicode `\p{…}`), anchors (`^`, `$`, `\b`, `\B`, `\A`, `\z`),
  alternation, repetition (`*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`, lazy
  forms), groups (capturing numbered, named `(?P<x>…)`/`(?<x>…)`,
  non-capturing, flag groups `(?i)`). Runs of literals are one part
  ("the text `foo`"). For example, `(\d{4})-(\d\d)` gives "group 1:" over
  "a digit, exactly 4 times", "the text `-`", "group 2:" over "a digit",
  "a digit".
- `Located { message, span }`: the parse error with its byte span in the
  pattern.
- Matching rules the find bar adds are said once at the end, not per part:
  case-insensitive unless Match Case, matched one row at a time (so `\n`
  never matches), whole word when Whole Word is on.
- `Pattern::groups_at(text, range) -> Option<Vec<(String /*$1 or ${name}*/, Option<Range<usize>>)>>`
  beside `replacement_at`: the groups of the match exactly at `range`.

### fe-workbench: the find bar

- **Explain.** With Regex on, an Explain toggle in the query field, after
  the Regex toggle. Use an icon kiln-ui already bundles (no new SVG). Its
  tooltip and accessible name: "Explain Pattern". On, a row under the find
  row (and under the replace row when that shows) lists the parts. Each
  part shows its source in the code font, then its sentence, indented by
  depth. Group headers show their number or name. The list follows the
  query as it's typed. Long lists cap at 8 rows and scroll. Off, or Regex
  off, the row goes. The toggle's state is kept as the other options are.
  It's not a find option and changes no match.
- **Errors.** With an invalid pattern, the row (shown even when Explain is
  off, while Regex is on) gives the error message and the pattern again
  in the code font with the error's span underlined in the error colour.
  The count keeps its error text as today.
- **Replace preview.** With the replace row shown, Regex on and a current
  match (the match the selection is), a line under the replace field
  shows `<match>` → `<its replacement>`, then each group as `$1 = "2024"`
  (named ones as `${year} = …`). A group that took no part reads `$2 = (no
  match)`. A reference in the replacement to a group the pattern lacks is
  flagged in the warning colour ("$3: the pattern has no group 3"), so the
  silent empty expansion is visible. Texts over 60 chars end in an
  ellipsis. With Preserve Case on, the preview shows the case-adjusted
  result, as `find.replace_next` would write it.
- **Assistive technology.** The explanation is a List whose items are
  named "<source>: <sentence>". The preview is a Label named by its text.
  The error is announced as the count's error is today.
- Layout and colours follow the find row's design
  (`docs/design/design-system.md`, Find and replace): code small for
  sources, muted text for sentences.
- Code in a new `crates/fe-workbench/src/find_regex_help.rs`, declared
  from `find_bar.rs` with `#[path]` (no `lib.rs` edit), with `find_bar.rs`
  changed only to place and feed it. Strings in `l10n/en-US/find.ftl`.

The Search panel's regex mode (`search_panel.rs`) and vim's `/` (vim
patterns, not `regex`) are not in this card. The panel can reuse
`find_regex_help.rs` in a follow-up; say so in the close-out.

## Tests

- `crates/fe-vim/tests/regex_explain.rs` (fe-vim's `tests/it.rs` lists it
  by itself): the parts and spans of `(\d{4})-(\d\d)`,
  `(?P<year>\d+)|x*?`, `[^a-z\s]+$`, `(?i)foo\b`, `\p{Greek}.`. Every AST
  node kind listed above gets a non-empty sentence (one pattern per kind).
  `(ab` and `a{2,1}` give `Located` errors whose spans point at the open
  group and the bad repetition. `groups_at` on `2024-12` with
  `(\d{4})-(\d\d)` gives `$1 = 0..4`, `$2 = 5..7`. An optional group that
  didn't match is `None`.
- `crates/fe-workbench/src/tests/find_regex_help.rs` (declared in
  `src/tests/mod.rs`): with Regex on and `(\d{4})-(\d\d)` typed, Explain
  shows the parts' rows. Typing `(ab` shows the error with its span, and
  the count still shows its error. With the replace row shown and `$2/$1`
  typed, the preview on the current match `2024-12` reads `2024-12 →
  12/2024` with `$1 = "2024"` and `$2 = "12"`. `$3` is flagged. Regex off
  hides Explain and the preview. Find Next moves the preview to the next
  match.
- `cargo nextest run -p fe-vim -p fe-workbench` passes, including the find
  bar's tests (`tests/find_bar.rs`, `tests/find_bar_b3.rs`,
  `find_replace_tests.rs`) unchanged.

## Implementation notes

- **fe-vim `search::explain`** (`crates/fe-vim/src/search/explain.rs`):
  `explain` parses with `regex_syntax::ast::parse::Parser`, then also
  translates to HIR, so errors `regex` raises past the syntax (an unknown
  `\p{…}`) are `Located` too. Headers (capturing and non-capturing groups,
  an alternation's "one of these alternatives:", a repeated group or
  sequence) span the whole construct and come before the parts under them;
  each `|` is an "or" part between its branches. A repeated atom is one part
  ("a digit, exactly 4 times"). `rules(&FindQuery)` gives the bar's matching
  rules, said once after the parts. `Pattern::groups_at` lives in
  explain.rs (a child of `search`, so it sees `Pattern`'s internals). It
  and `replacement_at` share one exact-match lookup, the new
  `Pattern::exactly_at` in replace.rs (its row's matches as a search takes
  them, walked only to `range`), so a match Whole Word rejects, or one
  overlapping the match before it, has no groups, and a fix to that rule
  is made once. `groups_at` takes a `&Deadline` beside the spec's
  `(text, range)`, so a lookup in the background can be stopped.
- **The preview never searches while drawing:** a draw reads the last
  lookup of the current match and its groups; when what that match
  depends on has changed (the editor, its buffer version, the selection,
  vim on or off, the query, the scope) it starts a new lookup in the
  background (`FindBar::look_up_preview`, as `EditorView::sync_find`
  counts) and the pane draws again when it lands. The lookup is
  `find_bar::current_range` (the selection, or with vim the match at the
  caret, split out of `current_match` and now taking the text, selection
  and vim flag, not the view) then one `groups_at` walk, under a
  `Deadline::cancelled_by` that passes once the lookup is replaced (it
  stops within a row) or at `search::time_limit`, as Replace would be cut
  short. Only a lookup for the key as it is now shows: while one runs the
  line is pending ("Finding the match…", muted, no replacement or groups,
  missing-group warnings still flagged, as they depend only on the
  pattern and template), held only if it showed before, so it keeps its
  place without showing another match's groups, or the same match's
  under another pattern. A lookup cut short lands as no preview and isn't
  tried again until the key changes. The replacement
  and Preserve Case aren't in the key: each draw expands the template
  from the groups found (`Replacement::expand_groups`, then
  `find_bar::as_replaced`, also split out of `current_match`, for
  Preserve Case and line breaks), so typing it searches nothing. The
  lookup runs inside the new `fe_vim::search::uncounted`, which leaves its
  calls out of `regex_calls`/`work_done`: gpui's test executor runs
  background work on the test's thread, and without it the lookup after
  a Find Next added to the calls `find_replace_interrupted`'s
  `a_match_found_past_the_limit_is_an_interruption` measures.
  `FindBar::previews` counts lookups and `looking_up` says one runs, for
  the tests.
- **Long content stays reachable:** the preview's pieces wrap onto more
  lines, so missing groups' warnings always show, and a piece wider than
  the row scrolls sideways; an invalid pattern's error sits on its own line
  over the pattern, which shows from 16 characters before the span
  (`…` before them) so the underline shows however long the pattern is,
  the rest scrolling; the explanation's list scrolls both ways, its rows
  laid out as wide as their source and sentence (`items_start`) so the list
  measures a wider row and scrolls it into view: a long source never
  squeezes its sentence out.
- **Extended `Replacement`** (replace.rs, added to scope in rev 2):
  `expand_groups` expands a parsed template from groups given by number,
  and `expand` now uses it; `references` lists the groups a template refers
  to, which `explain::missing_groups` checks, so it no longer re-reads the
  template by its own copy of `parse`'s rules.
- **Copy to share in a follow-up:** `truncated` in
  `crates/fe-workbench/src/find_regex_help.rs` is
  `crates/fe-workbench/src/git_commit.rs:820` (private there, out of
  scope); a shared text helper would serve both.
- **Copy to share in a follow-up:** `focus_input` in
  `crates/fe-workbench/src/tests/find_regex_help.rs` focuses the query or
  replace input as `type_in`/`focus_query` do in
  `crates/fe-workbench/src/tests/find_bar_b3.rs:50` and `:65` (private
  there, out of scope). Moving them to `src/tests/find_bar.rs` beside the
  other shared find-bar helpers would serve both. `find.show` from the
  replace input doesn't move focus to the query, so a test can't use it.
  Likewise `click` and `bounds` in that test file are `click`/`bounds` in
  `crates/fe-workbench/src/tests/find_bar_b3.rs:31` and `:25`, also private
  there; they belong beside `draw` in `src/tests/find_bar.rs`.
- **Reused:** `find_bar::current_match`'s parts, `current_range` and
  `as_replaced`, for the preview's match and its replacement (vim caret,
  Find in Selection and Preserve Case as Replace does them), kiln-ui's `ToggleButton::icon_only` with the bundled
  `Icon::ListTree`, `fe_ui::node`/`node_with` for the List, ListItems and
  Label, `CODE_SMALL` and `FontFamilies` for the code font, and the
  find-bar test helpers in `src/tests/find_bar.rs`.
- `field_toggles` still lists the three find options (the B3 test pins
  them); Explain follows them in the field as its own element
  (`find-explain`), shown only with Regex on. Its state is a `FindBar`
  field, kept across close and reopen as the options are.
- The Search panel's regex mode (`search_panel.rs`) can reuse
  `find_regex_help.rs`: `FindBar::regex_help`/`replace_preview` are the
  model and the `Explanation`, `ErrorLine` and `PreviewLine` elements draw
  it; a follow-up would lift them off `FindBar`.
