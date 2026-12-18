---
task_uid: "01ma2n4r3a0q42wnze3p1e50je"
task: "T2553"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-logstyle tests in tests/generic.rs and tests/structured.rs pass: each token kind of the generic pass and the JSON-lines and logfmt key roles is styled on fixtures, and generic and structured detection pick the right layer"
    required: true
    manual: false
  - id: "C2"
    text: "A 64 KiB line styles in under 2 ms in release; the line_cost example records §2's table in PERF.md"
    required: true
    manual: false
  - id: "C3"
    text: "A budgeted pass over 60 token-dense 64 KiB slices stops at 2 ms and resumes where it stopped"
    required: true
    manual: false
  - id: "C4"
    text: "Spans are sorted, non-overlapping and on char starts for invalid UTF-8 input"
    required: true
    manual: false
  - id: "C5"
    text: "fe-syntax test log_aliases passes: every log.* name resolves through Highlight::from_capture to an existing colour"
    required: true
    manual: false
  - id: "C6"
    text: "cargo nextest run -p fe-logstyle and cargo nextest run -p fe-syntax pass"
    required: true
    manual: false
---

# Log viewer L1: the fe-logstyle styler crate: a generic pass, JSON-lines and logfmt lexers, the 8 KiB cap, a per-row cache and a 2 ms frame budget, and log.* theme aliases

# Log viewer L1: the fe-logstyle styler crate

Card L1 of the approved log viewer design, docs/decisions/ywp7wcc7qq-log-viewer.md. Read §2 (all of it) and §3's Detection, and §9's L1 row: that row's scope and criteria are this card's.

## Change

A new GPUI-free crate `fe-logstyle` with `LineStyler`, `Span`, `LineFacts`, the generic pass (`regex::bytes`, Unicode off), the JSON-lines and logfmt lexers with the key roles, the 8 KiB cap and slice styling, the per-row style cache and the 2 ms frame budget (`Budget`, shared by L3 and L4), and generic and structured detection over the byte-bounded sample (§3's rules for those two layers). The `log.*` names are added to fe-syntax as aliases of existing colours (Q1). A `line_cost` example records §2's cost table in PERF.md. Precedent for a new GPUI-free crate: T241 (`7c6f9264d`).

Also, in docs/decisions/ywp7wcc7qq-log-viewer.md, change the record's status from proposed to approved (12-17) and write the user's answers to Q1-Q4 (below) under its open questions. Decision records are exempt from scope.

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
## Review F8 (lead respec 12-18): fix before landing

Round 3's F8 is the one finding left, and it is what holds C2 unmet: in `generic.rs` (:86, :336, :338) a
scheme with no body is rejected and the scan resets to `start + 1`, so each following byte matches the
remaining scheme again. `"a.".repeat(32766) + ":// "` (64 KiB) scans ~1.07 GB. Handle a rejected scheme
without retrying its overlapping suffixes, so each byte is examined O(1) times, and keep the generic
styling of the rejected text. Add bodyless long-scheme lines ending at whitespace, EOF and an unmatched
closer to `hostile()` in tests/generic.rs, so the whole-line and slice performance and scaling checks
cover them, and add the shape to the line_cost example and PERF.md's table. Then run rgt finish.

## Implementation notes

- **API** (`crates/fe-logstyle/src/lib.rs`): `LineStyler::style` and `Styler::{Generic, JsonLines, Logfmt}` as §2 states them, with `Span`, `LineFacts`, `Head` and `Level`; `names` holds every `log.*` name. A long row is styled with `Styler::style_slice(window, out)` over `slice_window(row_len, slice)` (the slice plus `SLICE_MARGIN`, 256 bytes, either side), with spans relative to the window, and `Styler::long_row_facts(prefix)` for its facts, so L4 never needs the whole row. `Budget` counts only the time spent in `Budget::run`, refuses work once `FRAME_BUDGET` (2 ms) is spent and remembers that (`deferred()`: ask for another frame). `StyleCache::style(key, budget, f)` returns a cached row free, styles a new one within the budget, or returns `None`; `RowKey` is (snapshot, row, slice), and a new snapshot drops the old rows. Detection is `sample_lines(bytes, at_end)` then `detect(lines, Entry::ByName | ByContent)`; L2 adds catalogue scoring ahead of the structured rules. `Styler::prepare()` compiles the generic pass (about 1.2 ms, once per process); `detect` calls it, so it happens off the UI thread, and a styler built some other way should be prepared before it reaches the UI.
- **Engine: regex-automata, not `regex::bytes::Regex`.** The generic pass is one `regex_automata::meta::Regex` built from eight patterns (`build_many`), Unicode off, leftmost-first by pattern order, so a match carries its kind as the pattern id. With `regex::bytes` and a capture group per kind, resolving the groups cost 1.9–3.2 ms on a token-dense 64 KiB line, over the 2 ms target; the multi-pattern regex takes 0.33–0.45 ms (PERF.md, "Log styling"). It's the engine `regex` is built on, with the same syntax and semantics; fe-vim already depends on `regex-automata = "0.4"` the same way, so the binary gains no new code. `regex` stays a dev-dependency for the example's comparison rows. L2 can compile the catalogue with `regex::bytes` as planned.
- **`log.literal`** (JSON's `true`, `false`, `null`) → `constant.builtin` is one name beyond the record's table: the record lexes literals but named no colour for them. Every built-in theme colours `constant`, which `constant.builtin` falls back to. The record's table has the row.
- **Char starts**: `floor_char_start` treats each maximal invalid sequence as one char, as `<[u8]>::utf8_chunks` and lossy decoding do, and spans' edges are floored to char starts. Flooring is monotone, so spans stay sorted and apart (a span that becomes empty is dropped). The tests check against a reference built from `utf8_chunks`.
- **Roles**: `err` and `error` values are drawn as `log.level.error`; a level value that isn't a level word is drawn as a string. Logfmt text between pairs, and role-less bare values, get the generic pass; a level key beats a level word.
- **C2 and C3 in tests**: `a_64_kib_line_styles_under_2_ms_in_release` asserts the time only in a release build (it checks spans in debug); `a_budgeted_frame_stops_at_2_ms_and_the_next_resumes` holds in any build: no row starts after 2 ms is spent, a refused frame asks for another, and each frame resumes at the first unstyled row.
- **Review round 1 (F1–F5)**:
  - F1: the JSON lexer follows JSON's grammar: matching brackets, key, `:`, value and `,` in turn, no trailing comma, JSON numbers, and strings with valid escapes and no control bytes. A line that breaks it is not whole, so it neither counts for detection nor is a head; styling turns generic from where it broke.
  - F2 (superseded by round 4's single string rule, below): a window cut short (`style_slice` with `reaches_row_end` false, and `long_row_facts`'s prefix) used a second regex in which a string may run to the end of the bytes, so a string whose closing quote is past the cut keeps its colour and hides the level words inside it. Tests compare `long_row_facts` with the whole row's facts. Not handled: a window that *starts* inside a string sees its quotes the wrong way round; nothing before the window says otherwise.
  - F3: `Styler::prepare` and `is_prepared`; the example times the cold compile and the first line after it, apart from the warm numbers (PERF.md).
  - F4: URLs end by fe-terminal's rule (balanced brackets, a quote closing the one before the URL, trailing `.,;:!?` dropped), and the bytes trimmed off are styled on their own.
  - F5: IPv6 with seven groups either side of `::`, `::` alone, and IPv4 tails are each one address; `::` touching a word (`std::fmt`) is not.
- **Review round 2 (F6, F7)**:
  - F6: the URL pattern is now only the scheme (`\b[A-Za-z][A-Za-z0-9+.\-]*://`), and `url_end` scans forward from it once; the next search starts where the URL ends. Before, a URL matched greedily to the next space and was trimmed back, so repeated `http://a)` rescanned the rest of the line per URL: 800 ms for 64 KiB in release. Tests: `a_64_kib_line_styles_under_2_ms_in_release` runs ten hostile shapes as whole lines and 8 KiB slices (under 2 ms each in release); `styling_cost_grows_linearly_with_the_line` checks 64 KiB costs under ten times 16 KiB in any build. Both fail on the old code (checked: 25 s vs 1.1 s in debug).
  - F7 is the follow-up below.
- **Review round 3 (F8, respec 12-18)**:
  - F8: a scheme with no URL after it is no longer retried from `start + 1` (which matched each shorter suffix of the scheme again: 3.7 s for `"a.".repeat(32766) + ":// "`). Its text, up to its `://`, is styled once by the same regex over that range, where no scheme can match, so its tokens keep their colours (`a_scheme_with_no_url_after_it_keeps_its_tokens`), and the scan goes on after the `://`.
  - Found while fixing it, the same kind of bug: an unbounded scheme (`[A-Za-z0-9+.\-]*`) held every search open to the end of a run of scheme bytes, for a scheme that might start before the match, so `a.1.a.1.…` took 0.31 s at 64 KiB. A scheme is now at most 16 bytes (`chrome-extension` is 16), so each search looks at most 19 bytes past its match: 0.53–0.83 ms. The other patterns don't do this: a string holds a search open only past its own quote, once, a path only starts at a `/`, and the rest are bounded.
  - `hostile()` has six new shapes: the long bodyless scheme ending at a space, the line's end and a closer, short bodyless schemes, and scheme bytes with numbers and with hyphens. The release check now times the row's last slice too, where the long scheme's `://` is. On the round-3 code both checks fail (3.7 s; 16 KiB 196 ms vs 64 KiB 3.8 s).
- **Review round 4 (F9, F10)**: one rule for strings now: a quote opens a string that runs to its closing quote or, with none, to the end of the bytes, in a whole line, a slice and a long row's start alike.
  - F9: with strings that had to close, `\" 1 \" 1 …` tried every quote to the line's end (each later quote is escaped), 0.98 s at 64 KiB for either quote kind; an unclosed quote is now matched once, to the end (0.14 ms). `hostile()` has escaped double and single quote runs.
  - F10: whole-row styling and `long_row_facts` agree on unclosed strings: both hide a level word after the quote (`an_unclosed_string_runs_to_the_end_everywhere`, for both quote kinds and a timestamped row; also against a slice from the row's start).
  - So the second regex for cut windows and `style_slice`'s `reaches_row_end` are gone: `style_slice(window, out)`. The cost of the rule: a stray unclosed quote colours the rest of its line as a string; a single quote inside a word (`don't`, `students'`) still opens nothing. A window that starts inside a string still sees its quotes the wrong way round, as before.
- **Copied, to share later (F4, F7)**: the URL end rule is now in two places: `crates/fe-terminal/src/links.rs:158` (`url_end`, over `char`s) and `crates/fe-logstyle/src/generic.rs:249` (`url_end`, over bytes). Its shared home would be a crate both depend on (fe-text, or a small new one); fe-terminal is outside this card's scope, and fe-logstyle can't depend on fe-terminal (it pulls in alacritty_terminal). A follow-up could move the byte version there and have the terminal call it.
- **Reused**: `Highlight::from_capture` and fe-syntax's `ALIASES`; no new widget or helper. The precedent for the crate's layout is fe-fileview (T241).
- **Carried T2426 F1**: filed T2563 (re-measure the 50-edit syntax diff on a quiet Mac and look at its cost); PERF.md's paragraph names it.
