# A log viewer mode: line-local styling over FileText and buffers, lnav's format catalogue, multi-line entries, appended files and follow mode

T548 (Mac T2550). A design card: this document is the only change. It answers
the user's question:

> "Can we add a log viewer mode that can read a huge file that parses the
> diverse set of log files out there with formatting. We should support
> massive files with line-level formatting only but we could have cases where a
> log line extends multiple lines like an exception in a java log. How do we
> handle the hundreds of different log formats out there? And the fact the file
> is constantly being appended to."

and the user's steer: the format catalogue is **lnav's format definitions**
(https://github.com/tstack/lnav, `src/formats/*.json`), if the licence allows.

**Status: approved (12-17).** Approver: **the user (Daryl Robbins)**, who
approved it as proposed, with the proposed answers to Q1–Q4 (see Open
questions). This card filed no implementation card; the cards in §9 are
filed from the approval, L1 (T2553) first.

Short answers, argued below:

- **Styling is line-local and stateless**, so it runs on the visible rows only:
  over fe-fileview's `FileText` at any size, and over an ordinary buffer below
  512 MiB, through one GPUI-free styler in a new crate, `fe-logstyle` (§2). It
  has three layers: a generic highlighter (timestamps, levels, numbers, strings,
  addresses), structured lines (JSON lines, logfmt), and a format catalogue.
  Not tree-sitter (§2).
- **The catalogue is lnav's**: 79 formats with 147 regexes, BSD-2-Clause,
  vendored at a pinned commit with lnav's copyright in NOTICE (§3). The 15
  patterns Rust `regex` refuses are **rewritten by hand in a credited patch
  file**. `fancy-regex` is not added, so every pattern, built-in, user or
  plugin, matches in linear time (§3, §8). Detection scores the first 1000 lines
  against every format off the UI thread, from at most 1 MiB of bytes, with the
  15 JSON formats scored by their declared fields. Compiling and scoring take
  about 20 ms on argon (§3).
- **Multi-line entries**: a format's head pattern marks where an entry starts.
  Other lines continue the entry and take its level. A screen that starts
  mid-entry scans back at most 256 KiB or 4096 lines (§4). Folding an entry
  works in the editor. The viewer gets no folds in v1.
- **Appends**: in log mode, a file that grew, with the same identity and the
  same first and last 4 KiB before the old end, is extended in place rather
  than offered for reload. Anything else is a rotation, and the file is
  reopened with a notice (§5). `FileView::check` keeps its contract, so other
  viewers still offer Reload. **Follow mode** pins the view to the bottom. Scrolling up turns it off,
  and End turns it back on.
- **The editable path needs an append fast path.** Today every append reloads
  the whole file. On argon that is 29 ms at 10 MiB, 283 ms at 100 MiB and 1.4 s
  at 400 MiB per append, 7.5 ms, 56 ms and 339 ms of it on the UI thread (§5).
- **Log mode is a mode, not a language**, like CSV table mode. It applies to
  both the editor and the read-only viewer, with one styler (§6).
- **Ten cards, all s or m** (§9). L1 (the styler) and L5 (appends in
  fe-fileview) can start at once.

**Where the numbers come from.** Each number in this record is marked
*measured* or *estimated*. Measured numbers were taken **on argon** (Linux,
Intel Xeon E-2386G, 12 threads, 62 GB, release build, rustc 1.98.1, page cache
warm, other lanes keeping the load average at 8–17), unless they are marked
**the card's, measured on the Mac** (the M3 Max figures in the card's spec,
cited for comparison only). Shared load moved timings by up to about 2× from
run to run, so where a case was run more than once the range is given. The
harness was a scratch crate in the session's scratchpad, outside the repository.
It used path dependencies on this branch's `fe-buffer`, `fe-fileview` and
`fe-text` crates, `regex` 1.13.1 (the version in `Cargo.lock`) and
`fancy-regex` 0.21.0. It was deleted afterwards and nothing of it is committed.

## 1. What was read, and the non-goals

**Non-goals:**

- **No editing in the read-only viewer.** Edit This File (T399) stays the way
  into an editor.
- **No log shipping, querying or SQL.** lnav's SQLite virtual tables, its
  `search-table` definitions and its `:` commands are out, now and in the
  catalogue import (§3 lists the schema fields ignored).
- **No network sources**: no syslog listener, no `journalctl` pipe, no
  `docker logs`, no HTTP. A log is a file at a path.
- **No change to how files open.** The 512 MiB line between the editor and the
  viewer (`docs/decisions/mmap-read-only.md`) stays where it is.

**Read in this repository, at the base (2a32f93):**

- [mmap-read-only.md](mmap-read-only.md) (T-18): why the viewer reads with
  `pread` into owned buffers, the 512 MiB threshold, and why metadata checks
  are a UX signal and not a safety mechanism.
- [qmzq9ejt4j-read-only-display.md](qmzq9ejt4j-read-only-display.md) (T272):
  fe-display reads through `&dyn TextSource`. A read-only `DisplayMap` never
  soft wraps or folds.
- Specs: `2gr2f5grvf` (T398, the viewer tab), `pz0fsftasb` (T269, the line
  index), `xrv2d629cv` (`ViewerModel`), `ftfj52y1kr` (T568, find in a large
  file).
- `crates/fe-fileview`: `lib.rs` (`FileView`, 256 KiB chunks, 64 of them
  cached, reads clamped to the length recorded at open, any short read is
  `ReadError::Changed`), `index.rs` (`LineIndex`: one checkpoint per 64 rows,
  8 bytes each, built on a thread, queries never wait), `source.rs` (`FileText`:
  file byte offsets, invalid UTF-8 read as `?` byte for byte, so a row's text
  is as long as its bytes), `stamp.rs` (length, mtime and identity: device and
  inode, or volume and file ID).
- `crates/fe-gpui/src/file_viewer.rs`: the viewer polls a building index every
  100 ms. Once the index is complete it re-stats every 2 s (`CHECK_INTERVAL`)
  and on focus, and any change turns the banner into "changed on disk." with
  Reload. `file_viewer/element.rs` lays out through
  `fe_display::layout::layout_frame`, passing `|_| Vec::new()` for the
  highlights and the fold candidates. Its shaper takes `SpanStyle` runs, "though
  nothing here sets one yet".
- `crates/fe-workbench/src/loader.rs`: `LARGE_FILE_BYTES` is 512 MiB.
  `loader::open` reads this machine's files ("tabs don't open through the
  window's hosts yet").
- `crates/fe-workbench/src/disk_sync.rs`: a watcher batch, a rescan or window
  activation checks open buffers. A clean buffer whose file changed is read
  whole through the window's `FsHost`, decoded, compared (`same_text`), and
  reloaded with `EditorModel::reload`. Changes found on disk go to local
  history.
- `crates/fe-workbench/src/csv_table.rs` (T2319): a mode keyed off the
  language (`csv`, `tsv`), on by default, `csv.toggle_table_mode` per editor,
  worked out off the UI thread after a 100 ms rest.
- `crates/fe-workbench/src/language_picker.rs` and
  `crates/fe-config/src/language_choices.rs`: Change Language Mode is a `Picker`
  over `fe_syntax::language_names()`. A pick is remembered per file, per
  project, in `<state_dir>/languages/<key>.toml`, under an advisory lock.
- `crates/fe-workbench/src/status_bar.rs`: items are data
  (`kiln_shell::StatusItem`). An item comes from the active pane item
  (`PaneItem::status_items`) or from the host.
- `crates/fe-editor/src/decorations.rs`: `DecorationProvider::decorations` is
  called once per painted frame with the shown range.
  `DecorationKind::Foreground(name)` draws text in the theme's colour for a
  highlight name. A name outside fe-syntax's vocabulary
  (`fe_syntax::Highlight::from_capture`) is dropped (`styled_foreground_spans`,
  `fe-gpui/src/element.rs`).
- `fe-buffer`'s `Buffer::reload`: `differing_ranges` walks both texts for the
  common prefix and suffix, then makes one edit, a transaction of the given
  origin. `EditorModel::reload` passes `Origin::User`.
- `fe-host`: `FsHost::stat`, `FsHost::read`, `FsHost::open_read` (default
  `Unsupported`; a local window's `LocalProjectFs` in `search_replace.rs`
  implements it, the remote host does not), and the remote host's `MAX_READ` of
  512 MiB (`fe-remote-client/src/remote/fs.rs`).
- `fe-terminal/src/links.rs`: the terminal's URL and path rules, for §6.
- [dqsjfernkt-plugins-stage-3.md](dqsjfernkt-plugins-stage-3.md) and
  `kiln-core/src/extension.rs` (declarative `[contributes]` kinds), for §3.
- lnav at `e985aab` (2026-12-13, its `master` on 2026-12-17): `LICENSE`,
  `README.md`, `src/formats/` (all 79 JSON files, its `README.md`,
  `formats.am`) and `src/pcrepp/pcre2pp.cc`.

**Decision:** the non-goals above stand. Nothing in v1 edits in the viewer,
queries, or reads anything that isn't a file.

## 2. Formatting layers

Every layer is **line-local and stateless**: a line in, styled ranges out, with
no memory of the lines before it. So a frame styles only the rows it shows.
That is what makes styling free of the file's size, and it works the same over
a `FileText` (any size, sparse, never fully read) and over a rope buffer. The
one piece of cross-line state, which entry a continuation line belongs to,
comes from a bounded scan (§4), not from a parse.

### The styler interface and its home

A new crate, **`crates/fe-logstyle`**, GPUI-free. Its consumers are
fe-workbench (the editor's decoration provider, §6) and fe-gpui (the viewer
element), so it sits below both. It depends on `regex` (already in the
workspace, 1.13.1) and `serde_json` (to load formats, §3), and on nothing of
ours. Lines are bytes, so the same code serves a lossy `FileText` row and a
slice of a rope.

```rust
/// A styled range of one line, in the line's bytes, with a highlight name.
pub struct Span { pub range: Range<u32>, pub name: &'static str }

/// What a line says about its entry (§4).
pub struct LineFacts {
    pub head: Head,              // Start, Continuation, or Unknown
    pub level: Option<Level>,    // Trace .. Fatal, from the line itself
}

pub trait LineStyler: Send + Sync {
    /// Styles `line`, which has no line break, appending sorted,
    /// non-overlapping spans to `out`.
    fn style(&self, line: &[u8], out: &mut Vec<Span>) -> LineFacts;
}
```

A `Styler` is one of `Generic`, `JsonLines`, `Logfmt` or `Format(Arc<Format>)`
(§3). It's built off the UI thread, shared by `Arc`, and `Send + Sync`, so the
viewer's element and the editor's provider call it in place. Span edges are
snapped to char starts before they reach the painter: with ASCII classes (§3) a
`.` can end mid-character.

### (a) The generic highlighter

One alternation regex with named groups, in this order (earlier wins):
timestamps (ISO 8601 and RFC 3339 with `T` or a space, fractional seconds and
an offset or `Z`; syslog `Mmm dd hh:mm:ss`; access-log `dd/Mon/yyyy:hh:mm:ss
±zzzz`; epoch seconds or milliseconds starting `1`, 10 digits with an optional
fraction), level words (`trace`, `debug`, `info`, `notice`, `warn`, `warning`,
`error`, `err`, `fatal`, `crit`, `critical`, `severe`, `panic`, in any case,
whole words), UUIDs, URLs (`scheme://…`), IPv4 with an optional port, IPv6,
double- and single-quoted strings with escapes, paths (two or more `/`
segments), `0x` hex, and numbers. A level word sets `LineFacts::level` only if
it is the line's first level word within its first 64 bytes. A level word in a
message body ("no error") is coloured but doesn't change the line's level.

### (b) Structured lines

- **JSON lines.** A line whose first non-blank byte is `{` is lexed (not
  parsed into a `Value`) into keys, strings, numbers and literals. Keys are
  `property`. The values of the common keys get their role: `ts`, `time`,
  `timestamp` and `@timestamp` are timestamps; `level`, `lvl`, `severity` and
  `log.level` are levels and set `LineFacts::level`; `msg` and `message` are
  left plain; `logger`, `caller`, `err` and `error`, and `trace_id` and
  `span_id` get the roles below. Nested objects are styled too, but only the
  top level's keys set roles. A line that isn't a whole object is styled as far
  as the lexer gets and then generically.
- **logfmt.** `key=value` pairs, the value bare or double-quoted with escapes,
  with the same key roles. A line counts as logfmt if it has three or more
  pairs (the detection rule, §3).

### (c) The catalogue

lnav's formats (§3): a line matching one of a format's regexes is styled by its
captures' roles. The `body` capture gets the generic pass, so numbers, strings
and addresses in a message are still coloured.

### How styles reach the theme

`DecorationKind::Foreground(name)` already draws a range in the theme's colour
for a highlight name, and the viewer's shaper takes the same colours as
`SpanStyle`. A name outside fe-syntax's vocabulary is dropped, though, so a bare
`log.error` would draw nothing. **Decision:** the styler emits `log.*` names,
and L1 adds them to fe-syntax's `ALIASES` (`crates/fe-syntax/src/highlight.rs`)
as aliases of names every built-in theme already colours. All 14 built-in themes
style each target name except `variable.parameter`, which two of them leave to
their foreground. So logs are coloured in every theme on day one, with no theme
edits and no change to the colour audit:

| Name | Alias of | Used for |
|---|---|---|
| `log.timestamp` | `comment` | timestamps, so the message reads first |
| `log.level.fatal`, `log.level.error` | `comment.fixme` | error and fatal level words, and their entries (below) |
| `log.level.warning` | `comment.warn` | warning level words and entries |
| `log.level.info` | `comment.note` | info and notice level words |
| `log.level.debug`, `log.level.trace` | `comment` | debug and trace level words |
| `log.key` | `property` | JSON and logfmt keys, format field names |
| `log.string` | `string` | quoted strings |
| `log.number` | `number` | numbers |
| `log.literal` | `constant.builtin` | JSON's `true`, `false` and `null` (added by L1; the six themes without `constant.builtin` draw it in `constant`'s colour) |
| `log.id` | `constant` | UUIDs, hex, `opid`, `trace_id`, `span_id`, thread ids |
| `log.address` | `markup.link.url` | URLs, IPv4 and IPv6, paths |
| `log.source` | `module` | logger, class, `caller`, source file and line |

**An entry at error, fatal or warning level** has its whole text drawn in its
level's colour, continuation lines included (§4), except for the timestamp.
That is lnav's behaviour, and it is what makes a stack trace stand out. Entries
at other levels get token colours.

**Open question Q1:** should the `log.*` names become real vocabulary entries
(`NAMES`, with their own colours in each theme and the colour audit) later? v1
doesn't need it.

### The per-line cost budget, and the long-line cap

Measured on argon, best of 10–50 runs, over 2 or 3 runs:

| Pass | 230-byte line | 64 KiB line |
|---|---|---|
| Generic, `regex::bytes` with ASCII classes | 3.6 µs | 1.06 ms token-dense (46,970 spans); 85 µs prose; 0.94 ms non-ASCII text |
| Generic, `regex::Regex` with Unicode classes | 4.8 µs | 1.56 ms token-dense; **14.4 ms non-ASCII text** |
| Generic over a 4 KiB slice (bytes, ASCII) | — | 66 µs |
| JSON lexer | 0.14 µs (193 bytes) | 80 µs |
| `serde_json::Value`, for comparison | 0.82 µs (193 bytes) | 481 µs |
| logfmt lexer | — | 56 µs |
| A catalogue regex's captures (`java_log/tasko`, the slowest of the 132 on a long line) | 0.7–1.6 µs | 1.5–2.9 ms |

**Decisions:**

- **The generic pass is a `regex::bytes::Regex` with Unicode off.** It is 15×
  faster than the Unicode version on non-ASCII text, it reads invalid UTF-8 as
  bytes without decoding, and it matches lnav's own semantics (§3).
- **The budget is per frame: 2 ms of styling** (estimated: an eighth of a
  60 Hz frame), whatever the rows hold. A typical row costs about 5 µs
  (measured, above), so a frame of 60 ordinary rows takes about 0.3 ms.
- **The cap:** a line longer than **8 KiB** gets the generic pass only, with no
  catalogue regex and no structured lexing. At 8 KiB the slowest catalogue
  regex costs about 0.2–0.36 ms per row (estimated, linear from the 64 KiB
  measurement). 8 KiB is also fe-display's `MAX_SHAPED_ROW_BYTES`, past which a
  row is laid out in slices and the `highlights` callback is "called once per
  slice of a long row". So a row over 8 KiB is styled **only over the slice
  asked for, plus 256 bytes either side**, never whole. A span cut there is
  drawn as far as it reaches. A slice of up to 8 KiB costs about 0.13 ms
  (estimated from the measured 66 µs for 4 KiB).
- **Over budget, styling continues on the next frame.** Styles are cached per
  row, keyed by the text's snapshot, the row and the slice. A frame that has
  spent 2 ms styling draws its remaining rows in the plain foreground and asks
  for another frame, which styles the next rows from where it stopped. The
  worst frame, 60 rows that are each a token-dense slice (about 8 ms of
  styling, estimated), is styled over about four frames, and scrolling then
  styles only the rows that come into view. L1 and L4 test exactly this
  frame: every frame spends at most 2 ms styling, and all its rows are styled
  within five frames.

### Why not tree-sitter

- **Whole-document parsing over a rope** is how fe-syntax works. A `FileText`
  at several GB is sparse by design: it never holds or reads the whole file
  (`mmap-read-only.md`). Every grammar's parse limit is at most 10 MiB, so no
  viewer file would ever be parsed.
- **Log formats are per-line regexes.** lnav's catalogue is 147 regexes, not
  grammars. A grammar per format would mean hundreds of grammars, each a
  compiled parser, for line shapes a regex states exactly.
- **No incremental benefit on appends.** Tree-sitter's strength is re-parsing
  after an edit. An append to a log changes nothing above it, and line-local
  styling already restyles only the new rows.
- **Detection** needs scoring every format against sample lines, which is a
  regex question.

`.jsonl`, `.ndjson` and `.jsonlines` open as JSON today (T2271, `language.rs`
`("jsonl", "json")`). **Decision:** log mode doesn't change that mapping. A JSON
lines file stays in the JSON language and gets log mode by detection (§6). The
grammar still parses it below its parse limit, and the log styler's `Foreground`
decorations draw over the syntax colours, adding level colours and entry
colours. Above the parse limit, and in the viewer, only the log styler runs.

**Decision:** one GPUI-free `LineStyler` in `fe-logstyle`. Three layers,
generic, structured and catalogue, on visible rows only. `log.*` names are
aliased onto existing highlight names. ASCII-class bytes regexes. Rows over
8 KiB get the generic pass over their visible slice only. A 2 ms styling budget
per frame, with per-row caching and the rest carried to the next frame. No
tree-sitter.

## 3. The format catalogue: lnav's formats

### Licence

Checked at lnav **`e985aab`** (`e985aab3c02c3f0db5cd2a53d6be43ddb079f33e`,
committed 2026-12-13, still `master` when fetched on 2026-12-17):

- `LICENSE` is **BSD-2-Clause**, "Copyright (c) 2009-2025, Timothy Stack. All
  rights reserved."
- The format files carry no licence of their own. `src/formats/README.md` says
  they "are converted to C by `bin2c` and compiled into the executable", so they
  are part of lnav and under its licence. (`java_log.json` mentions "license"
  only as a field name in a sample.)
- **Compatibility:** BSD-2-Clause is permissive and on `deny.toml`'s allow list,
  and it may ship inside an Apache-2.0 application. Its one condition on a
  binary is to "reproduce the above copyright notice, this list of conditions
  and the following disclaimer in the documentation and/or other materials
  provided with the distribution". The vendored JSON is data, not a crate, so
  cargo-deny never sees it. The repository's own attribution tests are the gate.

**Decision: the catalogue is lnav's formats.** The licence allows it, and the
hand-written fallback isn't needed.

### What the import carries (L2's scope)

- **`THIRD_PARTY.md`**: a section "Shipped BSD-2-Clause data", modelled on
  "Shipped CDLA-Permissive-2.0 data". It gives the path
  (`crates/fe-logstyle/formats/lnav/`), the upstream URL and commit,
  BSD-2-Clause, and a pointer to the patch file and what it changes.
- **`NOTICE`**: an entry naming lnav, "Copyright (c) 2009-2025, Timothy Stack",
  and BSD-2-Clause.
- **`LICENSES/BSD-2-Clause.txt`**: lnav's `LICENSE` text, verbatim.
- **`crates/fastedit/tests/notice.rs`**: `license_ids` knows only Apache-2.0,
  MIT, ISC and OFL-1.1, and `repo_files` loads only the texts it lists. L2
  teaches it BSD-2-Clause and lists `LICENSES/BSD-2-Clause.txt`, so the check
  that the text ships covers the new row.
- **No copied code.** L2 ports no C++ from lnav (its logfmt parser in
  `src/formats/logfmt/` included). `fe-logstyle`'s lexers are written fresh, so
  no "Adapted from" header or copied-code row is needed. `third_party.rs` reads
  only `.rs` and `.scm` headers, and the grammar-style credit (T1463: the row's
  licence cell) doesn't fit data under `crates/`, which is why it is a
  THIRD_PARTY.md section and a NOTICE entry.

### The counts (measured, at e985aab)

79 format files holding **79 formats** and **147 regexes**, 325 KB of JSON in
all. 15 formats are JSON lines (`file-type: json`), and one is `file-type:
tabular` (`windows_event_log`). 11 set `multiline: false`. 2 need an external
converter (`pcap_log`, `otel_collector_log`). There are **299 sample lines**:
295 belong to formats with regexes and 4 to JSON formats, and 8 samples span
several lines. Besides the format regexes, the level mappings and `highlights`
hold another **156 patterns**. `java_log` has the most regexes (22).

### The schema: what v1 uses and what it ignores

**Used in v1:**

- `regex.<name>.pattern`, with named captures, tried in the file's order. The
  first that matches decides the line, as in lnav.
- `level-field` and `level` (a level name mapped to a pattern tested against
  that field), and `level-pointer` for JSON.
- `timestamp-field`, `body-field`, `opid-field`, `thread-id-field`,
  `src-file-field`, `src-line-field`: which captures get which role in §2's
  table. `timestamp-format` isn't needed to colour a timestamp, so it is kept
  for later (§7).
- `value.<name>.kind` (`string`, `integer`, `float`, `quoted`, `json`,
  `boolean`, `timestamp`): `integer` and `float` are `log.number`, `quoted` is
  `log.string`, `json` is lexed as in §2. `hidden` and `foreign-key` are
  ignored.
- `highlights.<name>.pattern`: an extra pattern, styled as `log.id`. Only 4
  exist.
- `file-type: json` with `line-format`: the JSON keys a format names are its
  fields. `line-format`'s layout (lnav's re-rendering of a JSON line as text) is
  ignored. The line is shown as it is in the file.
- `multiline` (default true): false means every line is a head (§4).
- `sample` (with `level`): the golden tests below.
- `title`, `description`, `url`: the format picker's label and detail.

**Ignored:** `search-table` (SQL), `partitions`, `tags`, `action`,
`converter`, `timestamp-divisor`, `convert-to-local-time`, `ordered-by-time`,
`timestamp-anchor`, `timestamp-point-of-reference`, `duration-field`,
`duration-divisor`, `start-timestamp-field`, `time-field`, `hide-extra`,
`max-unrecognized-lines`, `file-pattern` (detection is by content, below) and
`file-type: tabular`. A format that needs a `converter` (pcap, OTel) is loaded
and never detected, since its files aren't text.

### The regex dialect

lnav compiles with PCRE2 and `PCRE2_UTF` but **not `PCRE2_UCP`**
(`src/pcrepp/pcre2pp.cc:144`), so `\w`, `\d`, `\s` and `\b` are ASCII-only
there. Rust `regex` has no look-around, atomic groups, possessive quantifiers
or backreferences. Every pattern uses `(?<name>…)` captures, which Rust `regex`
accepts.

Measured on argon, `regex` 1.13.1:

- **132 of 147 compile.** The 15 refused: 13 with a negative look-ahead
  (`access_log/ts-first-noquotes`, `asterisk_log/nofile`, `cups_log/default`,
  `java_log/vmw3`, `openstack_log/keystone`, `robot_fwk_log/std`,
  `rust_tracing_text_log/std`, `unifi_iptables_log/kernel-other-proto`,
  `unifi_log/kernel-other-proto`, `unifi_log/kernel-other`,
  `unifi_log/other`, `vdsm_log/v4.1` (also a backreference in a look-ahead
  across lines), `vmw_log/6.0+`), one atomic group (`vmw_log/vum-log4cpp`:
  `(?>…)`), and one PCRE class that neither crate reads
  (`robot_fwk_log/op`: `[^[(]`, where PCRE takes `[` as a literal).
- Of the 156 level and highlight patterns, **154 compile**. `syslog_log`'s
  `error` level uses look-behind and look-ahead around the word, and
  `logcat_log`'s `package` highlight uses a look-ahead.
- `fancy-regex` 0.21.0 compiles 14 of the 15. With it, 294 of the 295 sample
  lines of formats with regexes match their own format, against **248 of 295**
  with Rust `regex` alone. Two formats, `robot_fwk_log` and
  `rust_tracing_text_log`, would be lost entirely. (The card's Mac check, with
  `fancy-regex` 0.11.0, found the same 13 + 1 + 1 split.)
- Escaping one character, `[^\[(]`, makes `robot_fwk_log/op` compile and match
  its sample (measured).
- With Unicode off (`regex::bytes`, `unicode(false)`), which is lnav's ASCII
  semantics, the same 132 compile in **7–11 ms** in all, and the same 248
  samples match. With Unicode classes they take **100–213 ms**, the slowest
  single pattern 7–14 ms (`rails_log/std`). (The card's, measured on the Mac:
  365–617 ms, the slowest about 110 ms.)

The options:

1. **Skip and list.** This costs 47 of 295 samples and two whole formats.
   Rejected as the plan, kept as the fallback for a pattern that can't be
   rewritten.
2. **Rewrite by hand in a small patch file.** Most look-aheads exclude what
   another regex of the same format handles (`(?!TCP|UDP)` after the TCP and
   UDP patterns, `(?!")` before an unquoted field). lnav tries a format's
   regexes in order and takes the first match, so dropping the look-ahead or
   narrowing the class after it keeps the first match the same. lnav's own
   samples prove each rewrite.
3. **Add `fancy-regex`.** It isn't in `Cargo.lock`, and it is MIT. It
   backtracks inside its fancy parts, with a step limit, so a pattern's cost is
   bounded only by that limit, not linear. It would also be the engine for user
   and plugin formats, where a catastrophic pattern is the threat (§8).

**Decision: option 2.** All patterns compile as `regex::bytes::Regex` with
Unicode off. `crates/fe-logstyle/formats/lnav-patches.json` lists each patched
pattern as `{format, regex, upstream, replacement, why}`. That is the 15 format
regexes and the two level and highlight patterns (`syslog_log`'s `error`
becomes `(?i:\berrors?\b)|failed|failure`). The file is credited in
THIRD_PARTY.md as our changes to lnav's data. A test checks that each patch's
`upstream` still equals the vendored text, so a refresh that changes a patched
pattern fails until the patch is redone. A pattern that can't be rewritten
exactly is listed in the file as `skipped` with its reason, and the sample test
names its samples as expected misses. **`fancy-regex` is not added.**

### Pinning, refreshing and testing

- **Pinned**: the 79 files are vendored unchanged under
  `crates/fe-logstyle/formats/lnav/`, with `UPSTREAM` holding the commit
  (`e985aab3c02c3f0db5cd2a53d6be43ddb079f33e`) and the date.
  `crates/fe-logstyle/src/formats.rs` names each file with `include_str!`, and a
  test checks that every file in the directory is listed. No build script.
- **Refreshed** by hand, as a card of its own: copy `src/formats/*.json` at a
  new commit, update `UPSTREAM` and the THIRD_PARTY.md commit, and rerun the
  tests. A changed patched pattern fails the patch test, and a new pattern Rust
  can't compile fails the compile test, so neither slips through.
- **Tested** by lnav's samples as golden tests (`tests/lnav_samples.rs`).
  Every sample's first line (and for the 8 multi-line samples, every line) is
  styled by its own format. The head line must match one of the format's
  regexes, the lines after it must be continuations, and the level must equal
  the sample's `level` where it has one. The target is all 295 regex-format
  samples, less any listed as `skipped`. JSON formats have only 4 samples, so
  L2 also writes one representative line for each of the 15 JSON formats from
  its declared fields, kept as our own fixtures (`tests/fixtures/json_formats/`,
  not lnav's data). Each of those lines and the 4 samples, repeated to a sample,
  must **detect as its own format** and style the level its `level` mapping
  gives, not merely lex.
- **Size**: 325 KB of JSON in the binary (measured: the files' total size). L2
  measures the release binary before and after, as T241 did with PERF.md.

### Detection

- **Sample: bytes first, then lines.** The sample is read as **at most the
  first 1 MiB of bytes** before anything is split or decoded: in the viewer
  `FileView::bytes(0..min(len, 1 MiB))` (four cached chunks), in the editor
  the rope's first 1 MiB. It is **not** `FileView::rows_from`, which reads
  each line whole however long it is, so a newline-free multi-GB file would be
  read whole. The bytes are split at `\n` into at most 1000 lines, blank lines
  skipped. A final piece with no `\n` inside the 1 MiB is dropped, unless it is
  the whole file's end (the file is shorter than 1 MiB). A line is scored on its
  first 8 KiB only (the cap, §2). So a file of one 4 GB line reads 1 MiB,
  yields no lines and gets the generic layer if it entered by name. L2 tests
  exactly that with a 64 MiB newline-free file, checking through
  `FileView::cached_bytes` that no more than 1 MiB was read.
- **Scoring, regex formats**: each format's regexes are tried in turn on each
  line, and a format's score is the number of lines one of them matches.
  Continuation lines of a multi-line format score nothing, so a Java log with
  long traces still wins on its heads.
- **Scoring, the 15 JSON formats** (`file-type: json`, which have no regex): a
  line scores for a JSON format if it lexes as an object holding **every field
  the format declares as a role**: its `timestamp-field` (or `time-field`), its
  `level-field` (or `level-pointer`) and its `body-field`, where declared. A
  field naming a nested key is followed into nested objects, to a depth of 4.
  Ties between JSON formats are broken by specificity: the format with more of
  its `value` keys present on the scored lines wins, then the format whose
  `level` mapping accepts more of the lines' level values, then lnav's file
  order. A JSON format beats the generic JSON-lines layer whenever it reaches
  the threshold below.
- **Thresholds** (estimated, tuned by L2 against lnav's samples and a negative
  corpus):
  - A catalogue format wins with the highest score, if that score is at least 3
    lines and at least 10% of the sample. Ties go to lnav's file order.
  - Failing that, the generic JSON-lines layer wins if 50% of the lines lex
    as whole objects, and logfmt if 50% have three or more pairs.
  - Failing that, a file that entered log mode by name (§6) gets the generic
    layer.
  - A Plain Text file that didn't enter by name enters only if a catalogue or
    structured layer reaches 50% and its first non-blank line matches.
  - The negative corpus is the repository's own `crates/**/*.rs` and
    `docs/**/*.md`: none may be detected as a log.
- **Cost** (measured on argon, the cycled sample lines as the 1000 lines):
  compiling all 132 takes 7–11 ms (bytes, ASCII). Trying each format's regexes
  in turn on 1000 lines takes **6.3–14.3 ms**, 8.7 ms with the bytes regexes. A
  `RegexSet` of all 132 **exceeds the default 10 MiB size limit**. With the
  limit raised it builds in 115–205 ms, its first pass over 1000 lines takes
  40–72 ms while its lazy DFA fills, and later passes take 1.8–5.4 ms. (The
  card's, measured on the Mac: the set built in 1.2 s and scored in 3 ms, and
  in turn took 116 ms.)
- **Decision:** no `RegexSet`. One detection costs about 20 ms in all (compile
  once, then score in turn), against at least 155 ms for a set's build and
  first pass. The catalogue compiles once per process, **lazily, on a
  background thread**, on the first file that needs it. It is shared through a
  `OnceLock<Arc<Catalogue>>`, and detection runs on the background executor
  after it, never on the UI thread. A `Spinner` shows in the log status item
  while it runs (§6).

### The per-file override

The status bar's log item opens a format picker (§6): Auto Detect, Off,
Generic, JSON lines, logfmt, then the catalogue by title. A pick is remembered
per file.

**Decision: extend `fe_config::language_choices` rather than add a parallel
store.** `LanguageChoices` gains a second map, `log_formats: BTreeMap<String,
String>` (file path to format id, `generic`, `json`, `logfmt` or `off`), with
`#[serde(default)]`, so existing files still parse. It reuses the same project
keying, rootless key, advisory lock and `remembered` lookup. The language itself
isn't overloaded: a log format isn't a language (§6), and keeping them apart
lets a `.jsonl` file stay JSON with a remembered log format.

### User-added and plugin-added formats

- **User formats** (L10): `<config_dir>/log-formats/*.json`, in lnav's schema,
  loaded with the catalogue. A user format with the same name as a built-in
  replaces it.
- **lnav's own installed formats**: also read from
  `~/.lnav/formats/installed/*.json` when that directory exists (a setting,
  `logs.lnav_formats`, default on). They're the user's own files, and lnav's
  schema is ours.
- **Plugin formats**: a **declarative** extension kind, `log_formats`, a list of
  paths like `themes` (`[contributes] log_formats = ["formats/*.json"]`). It is
  data only, needs no code plugin or capability, and is declared in
  `crates/fastedit/src/config.rs` with the other kinds. It's a list of paths,
  not an array of tables, because kiln's manifest schema gives no diagnostics
  for keys inside arrays of tables. The stage-3 record's code plugins could
  later contribute through the same kind. Nothing in stage 3 changes.
- All of these compile under the same dialect (`regex::bytes`, Unicode off, no
  look-around). A pattern that doesn't compile is skipped, and the format is
  reported once in the problems list with the pattern's name and the error. The
  rest of the format still loads.

**Decision:** lnav's 79 formats, vendored at `e985aab` with the attribution
above. Rust `regex` only, with the 15 + 2 refused patterns rewritten in a
credited patch file and `fancy-regex` not added. lnav's 299 samples are the
golden tests. Detection scores 1000 lines in turn, off the UI thread, after a
lazy one-time compile. The override is remembered in `language_choices`. User,
lnav-installed and declarative-extension formats share the dialect.

## 4. Multi-line entries (Java stack traces)

**Heads and continuations.** With a catalogue format, a line that matches one
of the format's regexes is a **head**: it starts an entry. A line that doesn't
is a **continuation** of the entry above, and takes that entry's level, so a
stack trace under an ERROR line is drawn in the error colour (§2). A format with
`multiline: false` makes every line a head. With the generic and structured
layers, a line that starts with a timestamp, or is a JSON object, or has three
logfmt pairs, is a head. A line that is blank or starts with whitespace is a
continuation, and anything else is a head (`Head::Unknown`, treated as a head).

**Mid-entry screens: the bounded backward scan.** The first visible row may be
a continuation whose head is above the screen. The styler scans back from the
row above it, line by line, testing the format's head regexes, until it finds a
head or reaches **256 KiB or 4096 lines, whichever comes first**. 256 KiB is
`CHUNK_BYTES`, one cached chunk or at most two.

- Measured on argon, the worst case (no head within the bound): a file of one
  ERROR line and 8 MiB of `\tat com.example…(Handler.java:N)` frames, about 64
  bytes each, scanned from its middle with `java_log`'s 21 compilable regexes,
  read through a real `FileView`:

  | Bound | Lines | First scan (chunk cache cold) | Repeat |
  |---|---|---|---|
  | 64 KiB | 1014 | 1.5–1.6 ms | 0.55 ms |
  | **256 KiB** | **4055** | **2.6–2.9 ms** | **2.1–2.3 ms** |
  | 1 MiB | 16216 | 10.7–13.7 ms | 8.8–10.0 ms |

  A `RegexSet` of the format's heads (small enough for the default limit)
  scans the 256 KiB in 1.75–1.8 ms. `java_log` has the most regexes of any
  format, so this is the slowest case.
- The result is cached per view, keyed by the text's snapshot (the viewer's
  generation, the buffer's version) and the top row, so scrolling within an
  entry doesn't scan again.
- **When the bound is hit**, the rows above the first head on screen are drawn
  as continuations of an entry of **unknown level**, with no level colour and
  the generic pass only. The gutter's first row gets a muted `↑` mark
  ("entry starts above"). If the entry-start index (below) has been built, it
  answers instead and the bound doesn't apply.

**Folding an entry.**

- **In the editor**: an entry with continuation rows is a fold candidate from
  its head to its last continuation. The provider gives
  `EditorModel::fold(candidate_at)` and `fold_all(candidates)` those ranges.
  The candidates for the visible rows come from the same forward pass that
  styles them. Fold All, and the "next/previous entry" moves, use the
  entry-start index on a buffer of more than 50,000 rows, and a direct scan
  below that.
- **In the viewer: no folds in v1.** A read-only `DisplayMap` never folds
  (T272), and its fold map is built on buffer anchors. Folding a `FileText`
  needs a fold map over a `SourceId` and rows. Rows are stable in an
  append-only file but reset on rotation. That is new code in fe-display's
  `display_map.rs` and the fold gutter in `file_viewer/element.rs`, an m card at
  least (estimated). The viewer shows multi-line entries coloured but unfolded.

**The entry-start index (optional, background).** It's a bitmap, **one bit per
row**, set where a row is a head, built on a thread as `LineIndex` is, only
when asked for (Fold All, entry navigation, or the backward scan hitting its
bound). One bit per row is **8 bytes per 64 rows, exactly the line index's own
footprint**, so building it doubles the index's memory and no more. That is
521 KB for the 4.17 M rows of a 400 MiB file (measured row count), and 512 MiB
at `u32::MAX` rows, as the line index itself. Building it runs the head regexes
on every row: about 0.5 µs per row from the scan above, so **about 2.3 s for a
400 MiB file and 25 s for 4 GB** (estimated, extrapolated from the measured
backward-scan rate). It never blocks the screen.

**Keeping the bitmap true.** A head bit depends on the text and on the format,
so the bitmap carries a **key**: the source (the viewer's `FileView` and its
open generation, or the buffer's id), the text's version (the viewer's
snapshot length and generation, or the buffer's `Version`), and the styler's
identity (format id, a per-file override, and the catalogue's generation,
which user and extension formats bump). A build job is started with the key it
read and keeps its result only if the key is still current when it lands.
Otherwise it is dropped and, if still wanted, started again. A bitmap whose
key is stale is never read: the bounded scan answers until the rebuild lands.
The transitions:

- **A verified append** (the viewer's `Grew`, §5, or the editor's append fast
  path) keeps the bits before the old last row. The old last row is classified
  again, since it may have been a partial line, and the job carries on from
  there. This is the only case that extends instead of rebuilding.
- **A rotation** or reopen drops the bitmap.
- **A format change** (detection landing differently, the picker, an override,
  user or extension formats reloading) drops it.
- **An ordinary edit in the editor** keeps the bits for the rows before the
  first edited row, which are unchanged, and drops the rest. A background job
  rebuilds from there. Until it lands, Fold All and the entry moves past the
  kept prefix use the bounded scan.

L8 tests each transition: an append extends, a rotation, a format pick and an
edit mid-file each give the right bits once rebuilt, and a build whose source
changed while it ran is discarded (held with a stepped build, as
`LineIndex::build_stepped` holds an index).

**Decision:** heads by the format's regexes, continuations inherit level and
colour. The backward scan is bounded at 256 KiB or 4096 lines (measured at 2.1
to 2.9 ms on argon in the worst case), and past the bound rows are drawn as an
entry of unknown level with an `↑` mark. Entries fold in the editor only. The
entry-start index is a one-bit-per-row bitmap built on demand.

**Open question Q2:** is folding in the viewer wanted enough for its own m card
(fe-display's read-only fold map) after v1?

## 5. Appended files

**Today.** `FileView` reads only up to the length recorded at open.
`FileView::check` turns any change of length, mtime or identity into
`Freshness::Changed`. The viewer re-stats every 2 s once its index is complete,
and a change turns the banner into "changed on disk." with Reload. A growing log
therefore shows a Reload banner within 2 s of every write, and never shows the
new lines without a click.

### The append check

**`FileView::check` keeps its contract.** It still answers `Changed` for any
change, an append included. Its callers rely on that: the viewer's reload
banner (`file_viewer.rs`), the hex viewer's (`hex_viewer.rs:646`), and Edit
This File's refusal (`pane.rs:924`, `pane.rs:969`). The append check is a
**separate call, `FileView::check_growth()`**, answering `Growth::Unchanged`,
`Growth::Grew { len }` or `Growth::Changed`. Only a log-mode viewer calls it
(L6). The hex viewer and a viewer not in log mode keep calling `check` and keep
offering Reload on growth, until a card of their own teaches them to extend.

In `check_growth`, with the file's identity (device and inode, or volume and
file ID) unchanged and its length grown, the bytes before the old end are
compared:

- **What's compared**: the **first 4 KiB** of the file and the **last 4 KiB
  before the old end**, kept as bytes in the view (8 KiB per view). Nothing is
  hashed, since comparing kept bytes is exact and as cheap. The tail catches a
  file rewritten in place, and the head catches `copytruncate` followed by
  growth past the old length between two checks, where the tail could by chance
  look the same.
- **Cost (measured on argon, 400 MiB file, page cache warm)**: a `stat`, two 4
  KiB `pread`s and the compare take **1.6 µs**. The `stat` alone takes 0.4 µs.
  With 64 KiB each it takes 9.7 µs. For comparison, a CRC-32 of 4 KiB takes 0.1
  µs and of 64 KiB 1.0 µs, so hashing would save memory, not time. Cold-cache
  reads are bounded by the disk, and were not measured.
- **It's a UX signal, not a safety one**, as T-18 says. Reads stay safe
  because they copy and report short reads.

### Growing in place

If `check_growth` answers `Grew` (identity the same, length grown, head and
tail equal), the log-mode viewer **extends** the view:

- `FileView` keeps its length in an `AtomicU64` instead of a fixed stamp and
  gains `grow(new_len)`. Growing drops the cached last chunk if it was shorter
  than `CHUNK_BYTES`, since it is now stale-short. Reads past the old length
  become allowed.
- `LineIndex` gains `extend`: the scan resumes from the bytes it had scanned,
  on the same kind of thread, and the state goes from `Complete` back to
  `Building` and then `Complete`. Queries answer from what's found, as today.
  The index scans at **about 3 GB/s** (measured on argon: `LineIndex::build`
  over 400 MiB, page cache warm, 132 ms), so an append of a few KB is indexed in
  microseconds and 1 MiB in about 0.3 ms (estimated from that rate).
- `FileText` snapshots already record their own length and last row, so an old
  snapshot is still consistent. The viewer's `refresh` takes a new one, as it
  does while an index builds.
- **The partial last line** (no trailing `\n`) is the last row of a complete
  index and is drawn as it is. When the rest of it arrives, the row's length
  changes, so its styles, which are never cached past a row's length, are
  worked out again on the next frame. A partial line is styled as a line
  (it may be a head), so a slow writer's half line looks right as soon as it is
  readable.

### The rotation rule

Any of these is a **rotation**: the length **shrank**, the **identity
changed** (logrotate's default `create` renames the old file and creates a new
one at the path), or the **head or tail compare failed** (`copytruncate`, a
rewrite). A rotation **reopens the path** (`tail -F` semantics: follow the name,
not the descriptor), rebuilds the index, and shows a transient notice in the
banner: "*name* was rotated; showing the new file." There is no Reload click
while following. When not following, the banner offers Reload as it does today,
with the new wording.

### Follow mode

- **On** when the view's last row is on screen and an append lands: the view
  scrolls to keep the new last row at the bottom. The editor also moves a
  caret that was at the end of the text to the new end.
- **Off** as soon as the user scrolls up, moves the caret off the last row, or
  selects text: reading something mustn't be scrolled away.
- **Back on** with End of document (`cmd-down`, `ctrl-end`, vim's `G`), with a
  click on the pill, or by scrolling back to the bottom.
- **The pill**: a status-bar item, "Following" with an arrow-down icon, shown
  only while log mode is on. Its tone shows on or off. A click toggles it, and
  turning it on jumps to the end. It is a `kiln_shell::StatusItem`, like the
  Restricted Mode pill.
- **Events**: when the file is under the window's root, fe-project's watcher
  (`FsChange::Path`, or a `Rescan`) triggers a check at once. Every log view
  also **polls every 1 s while following** and every 2 s (today's
  `CHECK_INTERVAL`) otherwise, because a log outside the root (`/var/log/…`)
  gets no watcher events, and a watcher can drop events under a burst. At 1.6
  µs a check (measured), polling costs nothing that matters.
- **Cost per append in the viewer** (estimated from the measured parts): a check
  at 1.6 µs and indexing at about 3 GB/s, so **about 0.3 ms of check and
  indexing per MiB appended**, off the UI thread. On the UI thread an append
  costs one frame's layout of the rows that came into view, plus at most the
  2 ms styling budget (§2), with any rows left over styled on the next frames.
  All of it is independent of the file's size.

### Remote windows

**The large-file viewer doesn't work in a remote window today.** `Pane`
opens tabs through `loader::open`, which reads this machine's path (the
comment at `loader.rs:276`), and `FileView::open` takes a local `File`. The
remote `FsHost` keeps the trait's `Unsupported` `open_read` and refuses reads
over `MAX_READ` (512 MiB). Remote buffers below 512 MiB do follow the host's
disk: `disk_sync.rs` stats and reads through the window's `FsHost`.

**For follow over remote** a `FileView` needs a source that isn't a `File`:
`FileView` over `Box<dyn ReadAt>` from `FsHost::open_read`, the remote host
implementing `open_read` (a new `FsOp` with ranged reads, which only a remote
card can add), and `FsHost::stat` for the check. The remote host already
reports watcher batches. **Decision:** out of v1 (§7). The editable path below
512 MiB gets the fast path where the host offers `open_read` and keeps today's
whole-file reload where it doesn't.

### The editable buffer path below 512 MiB

`disk_sync.rs` handles a clean buffer whose file changed like this: it reads the
whole file through the host and decodes it on the background executor
(`Buffer::read_bytes`), then on the UI thread runs `same_text` and
`EditorModel::reload`. That calls `Buffer::reload`, which walks both ropes for
the common prefix (`differing_ranges`) and makes one `Origin::User` edit.
Measured on argon, one ~95-byte line appended to a log of ~100-byte lines, each
phase the best of 5 appends:

| File | Read (bg) | Decode (bg) | `same_text` (UI) | `Buffer::reload` (UI) | Total | Peak memory, before → after |
|---|---|---|---|---|---|---|
| 10 MiB | 1.7 ms | 19.1 ms | 31 ns | **7.5 ms** | 29 ms | 24 → 36 MiB |
| 100 MiB | 36 ms | 190 ms | 130 ns | **56 ms** | 283 ms | 215 → 328 MiB |
| 400 MiB | 159 ms | 869 ms | 182 ns | **339 ms** | 1.40 s | 852 → 1301 MiB |

(`same_text` is quick here only because an append changes the length. The
totals leave out `sync_display` and the local history write. Peak memory is
`VmHWM`.)

Undo history: after 100 such reloads the buffer's history was charged
**49,230 bytes**, about 490 bytes per append (measured at 10 and 100 MiB). They
are all `Origin::User` transactions, so they **share the user's undo stack and
its 16 MiB per-origin cap**: Ctrl+Z first undoes the latest append, and a long
follow pushes the user's own older edits out of history. Local history
(`record_history`) also writes a full copy of the file for every change found
on disk, if it is under 4 MiB, up to 100 entries per file: a 3 MiB log
appended every second writes 3 MB/s of history.

**Decision: an append fast path is needed.** At 100 MiB a single append
freezes the UI for longer than three frames, and at 400 MiB for a third of a
second, every append. In L7:

- **When**: the buffer is clean, its disk stamp's identity matches the new
  stat, the new length is greater, the encoding is UTF-8 without a BOM, and the
  host offers `open_read`. Otherwise today's whole-file path runs.
- **The window, in raw file coordinates.** Let `s` be the start of the line
  holding byte `old_len − 4 KiB`: the byte after the last `\n` at or before
  it, looking back at most 64 KiB. For a file shorter than 4 KiB, `s` is 0. If
  there is no `\n` within 64 KiB (one very long last line), the whole-file path
  runs. `raw[s, new_len)` is read with `open_read`, in one read.
- **Why a line start.** Decoding is local after a `\n`. `\n` is ASCII, so UTF-8
  is in step there, and no `\r` is pending, so `\r\n` and a lone `\r` (which
  `Text` also turns into `\n`) normalise exactly as they do in a decode of the
  whole file. So, if the file's prefix is unchanged, `decode(raw[s, old_len))`
  is exactly the buffer's text from some offset to its end, and
  `decode(raw[s, new_len))` is exactly what a whole-file reload would hold from
  that offset. Both use the load's decoder (`Buffer::read_bytes`).
- **Check, then replace, not insert.** Let `D = decode(raw[s, old_len))`. The
  buffer's last `D.len()` bytes must equal `D`. If they do, the buffer's suffix
  `[len − D.len(), len)` is **replaced** with `decode(raw[s, new_len))`. That
  is what makes a `\r` that ended the old file and a `\n` that starts the
  append one line break, as a reload makes them: the old decode turned the lone
  `\r` into a `\n`, which the window's single `\n` replaces. It also decodes a
  character split across the old end whole. The replacement is trimmed by its
  common prefix and suffix with `D` (`differing_ranges` on the two short
  texts), so the edit covers only what changed and anchors before it keep their
  places. A window whose decode replaced invalid bytes, or a buffer whose load
  did, takes the whole-file path, so the buffer's record of replaced bytes stays
  exact.
- **Adopted atomically, so the buffer stays clean.** `Buffer::set_disk_stamp`
  changes only metadata. Editing and then setting the stamp would leave the
  buffer dirty, and the next append would go to the Reload or Keep Mine prompt.
  So L7 extends `Buffer::reload` with a sibling, **`Buffer::reload_tail(from,
  expected, replacement, stamp, origin)`**, and `EditorModel::reload_tail`
  beside `EditorModel::reload` (`fe-editor/src/disk.rs`). It first
  revalidates: the buffer is still clean, its version is the one the check
  captured, and its text from `from` still equals `expected`. Otherwise it
  refuses, and disk_sync starts the check over, as it does today when a stamp
  moved. Then it makes the one edit under `origin` and finishes as `reload`
  does: `mark_saved` (so the saved text, which `is_dirty` compares, is the new
  text), the disk stamp, and `rebase_pending`. The encoding and line ending are
  kept, since the window can't see the whole file. L7's tests: repeated appends
  leave an untouched buffer clean, with no prompt; a CRLF log takes the fast
  path on every append; `\r` at the old end then `\n` at the start of the
  append gives one line break, as a whole-file reload does; a 2-, 3- or 4-byte
  character split across the old end decodes whole; a file shorter than 4 KiB;
  a buffer edited between the check and the landing is refused and checked
  again.
- **Cost**: independent of the file's size: the read and decode of the window
  (at most 64 KiB before the old end, plus the new bytes), one compare of `D`,
  and a rope edit near the end. **Under 1 ms for appends of a few KB**
  (estimated: T-18 measured a rope edit at 15–25 µs on the Mac, and the read
  and compare are the 1.6 µs check above).
- **Undo**: appends are edits of their own origin, `Origin::Host("disk")`.
  The editor undoes only its own origin (`EditorModel::undo` filters on
  `self.origin`), so Ctrl+Z never undoes an append, and appends are charged to
  their own 16 MiB cap, trimmed oldest first. At 490 bytes an append that cap
  lasts about 34,000 appends (estimated). The user's own history is untouched.
- **Local history**: an append found on disk records **no** local-history
  entry. The next save or non-append change records the whole text as today. An
  append adds nothing worth restoring to.
- The whole-file path's `Origin::User` reload is unchanged for non-append
  changes. Whether a reload should be undoable at all is outside this design.

**Decision (§5):** `FileView::check` keeps its contract. A separate
`check_growth`, used only by log-mode viewers, compares the first 4 KiB and the
4 KiB before the old end (1.6 µs measured). Grown files extend `FileView` and `LineIndex` in
place. Shrinking, a changed identity or a failed compare is a rotation that
reopens the path with a notice. Follow mode has the rules and pill above,
watcher events plus a 1 s poll, and no remote viewer in v1. The editable path
gets an append fast path: a line-start window read in raw file coordinates,
which replaces the buffer's matching suffix and is adopted atomically as saved
by `Buffer::reload_tail`, under its own undo origin, with no local-history
entry per append.

## 6. Entering log mode, and where it applies

**Log mode is a mode over the file's language, not a language.** Change
Language Mode lists `fe_syntax::language_names()`, which are grammars. A log has
no grammar, and a `.jsonl` log should stay JSON. CSV table mode is the
precedent: on for a matching file, toggled per editor, with its own command.
The status bar shows the format, not a language: Plain Text (or JSON) stays in
the language item, and a log item beside it reads "Log: Java log",
"Log: JSON lines" or "Log: Generic".

**How it turns on:**

- **By name**: `*.log`, `*.log.<n>` (rotated: `app.log.1`), `*.log.<date>`,
  `*.out`, `catalina.out`, `syslog`, `messages`, `kern.log`, `auth.log`, and any
  file under a directory named `log` or `logs`, if its language is Plain Text.
  Compressed rotations (`.gz`) are out (§7).
- **By content**: a Plain Text file of any name, or a `.jsonl`, `.ndjson` or
  `.jsonlines` file, by §3's stricter rule.
- **By command**: **`Log: Toggle Log Mode`** (`log.toggle_log_mode`), as `CSV:
  Toggle Table Mode` is in `csv_table.rs`, in the `editor` and `FileViewer`
  contexts. Turning it off is remembered as `off` for the file (§3).
- **By the format picker** (`log.select_format`), from the status item or the
  palette.

**Where it applies: both**, with one styler. The editable buffer below 512 MiB
gets it through a `DecorationProvider` in fe-workbench (`log_mode.rs`), whose
`decorations` styles the frame's shown range from the snapshot. The read-only
viewer at or above 512 MiB gets it through `file_viewer/element.rs`'s
`highlights` closure, the place where "nothing here sets one yet". Both get
spans from `fe-logstyle` and resolve names through the same theme lookup. The
viewer's entry, detection and status item live in fe-gpui's `file_viewer`, since
fe-gpui doesn't depend on fe-workbench.

**Reuse** (AGENTS.md, `docs/components.md`):

| Need | Existing component | How |
|---|---|---|
| Format picker | `Picker`, `PickerDelegate` (`kiln/crates/kiln-shell/src/picker.rs`, and `crates/fe-workbench/src/picker.rs` as `language_picker.rs` uses it) | a delegate beside `language_picker.rs` |
| Log and follow status items | `kiln_shell::StatusItem`, host items in `status_bar.rs`, the viewer's `status_items` in `file_viewer/pane_item.rs` | new item ids, no new widget |
| Detection in progress | `Spinner` (`kiln/crates/kiln-ui/src/spinner.rs`) | in the log item while scoring |
| Editor styling | `DecorationProvider`, `DecorationKind::Foreground` (`crates/fe-editor/src/decorations.rs`) | a provider, no new decoration kind |
| Viewer styling | `layout_frame`'s `highlights` closure and `SpanStyle` runs (`crates/fe-gpui/src/file_viewer/element.rs`) | fill the closure |
| Per-file memory | `fe_config::language_choices` | a second map (§3) |
| Mode toggle and following edits | `csv_table.rs`'s per-window state, `REST` and background work | same shape in `log_mode.rs` |
| Folding | `EditorModel::fold`, `fold_all` | candidates from the styler (§4) |
| URL rule | `fe-terminal/src/links.rs` (`url_end`: closing brackets, trailing punctuation) | the generic pass's URL end must agree with it; opening links from a log is out of v1, and a card that adds it reuses `links.rs` rather than copying it |

**Decision:** log mode is a per-file mode over Plain Text or JSON, entered by
name, content, command or picker. It applies to both the editor and the viewer
with one styler. The status bar shows "Log: *format*" beside the language, and
everything is built from the components above.

## 7. Out of v1 (list only)

- A level filter (show only warnings and errors).
- A filter-in or filter-out view by text or regex.
- Jump to a timestamp, and a timeline or histogram.
- Merging several files by time, and any use of `timestamp-format`.
- lnav's SQL, `search-table`s, partitions, tags and actions.
- Compressed logs (`.gz`, `.bz2`, `.zst`) and archives.
- The viewer in remote windows, and following a remote file (§5).
- Folding in the viewer (§4, Q2).
- Opening URLs and paths from a log (`links.rs`'s rules, later).
- Pretty-printing JSON lines (lnav's `line-format` rendering).
- Rendering terminal colours (ANSI SGR) as colours (§8).
- Pinning a format by `file-pattern`, and `journalctl` and `pcap` converters.
- Marks, bookmarks and "next error" navigation beyond the entry moves in §4.

## 8. Security and limits

A log is untrusted input: anyone who can make a service log a line controls
part of it. The format files are trusted only if they are built-in.

- **Pathological regexes.** Every pattern, built-in, user, lnav-installed or
  plugin, compiles with Rust `regex`, whose matching is linear in the input
  (finite automata, no backtracking). A hostile line can't make a pattern blow
  up. That is the main reason `fancy-regex` isn't added (§3): its fancy parts
  backtrack, bounded only by a step limit, and it would have been the engine for
  user and plugin patterns too.
- **Catastrophic patterns from users or plugins.** In Rust `regex` a bad
  pattern costs at compile time, not per line. Compilation is capped by the
  default size limit (10 MiB per pattern, the limit the full `RegexSet`
  exceeded): a pattern over it is refused and reported like an uncompilable
  one. Compilation runs off the UI thread. A format with more than 64 regexes,
  or a pattern over 8 KiB of source, is refused (estimated caps; lnav's largest
  are 22 regexes in a format, `java_log`, and a 1004-byte pattern,
  `alb_log/std`, measured).
- **Huge lines.** The 8 KiB cap, the slice rule and the 2 ms frame budget
  (§2) bound per-row and per-frame styling. fe-display already caps a shaped row (`MAX_SHAPED_ROW_BYTES`) and
  indexes long rows lazily (`LongRows`). A file with no line breaks reads as
  one long row in slices, as it does today.
- **Invalid UTF-8.** `FileText` reads each invalid byte as `?` with offsets
  kept. Buffers decode lossily on load. The styler matches bytes with ASCII
  classes, so invalid bytes are never decoded twice and can't shift a span.
- **Terminal escape sequences** in the text (`ESC [ 31 m`) are **shown, never
  interpreted**. They are drawn as the text holds them, the ESC byte as the
  editor and the viewer draw any control character today, and the styler gives
  them no meaning. Nothing passes a log's text to a terminal, a shell or a URL
  opener.
- **Memory.** The catalogue's compiled regexes are shared once per process.
  Per view, the append check keeps 8 KiB and the entry-start index 1 bit per
  row, built on demand. The viewer's 16 MiB chunk cache and the line index are
  unchanged.
- **Detection cost.** Bounded by a byte read of at most 1 MiB, split into at
  most 1000 lines scored on their first 8 KiB each, off the UI thread. A
  newline-free file can't make detection read more (§3).

**Decision:** linear-time matching for every pattern, the size and count caps
above, lossy bytes, and escape sequences shown as text.

## 9. Proposed card breakdown

Every card is s or m, lands on its own, and puts new tests in new files. The
scope paths follow the closest landed precedents:

| Precedent | Commit | What it touched |
|---|---|---|
| T241, a new GPUI-free crate | `7c6f9264d` | `Cargo.toml`, `Cargo.lock`, `PERF.md`, `crates/fe-fileview/{Cargo.toml, examples/*.rs, src/*.rs, tests/*.rs}` |
| T269, the line index | `973384cf2` | `PERF.md`, `crates/fe-fileview/{examples/line_index.rs, src/index.rs, src/lib.rs, tests/index.rs}` |
| T271, `FileText` | `700bc618f` | `Cargo.lock`, `crates/fe-fileview/{Cargo.toml, src/lib.rs, src/source.rs, tests/source.rs}` |
| T397, the viewer's reload banner | `578d5b367` | `crates/fe-gpui/src/file_viewer.rs`, `file_viewer/pane_item.rs`, `file_viewer/pane_item_tests.rs`, `crates/fe-gpui/src/pane_item.rs` |
| T398, the viewer tab | `4fb482fc9` | `crates/fe-workbench/src/{loader.rs, pane.rs, workbench.rs, lib.rs}`, `large_file_tests.rs`, and one-line fixes in ~50 test files |
| T399, Edit This File | `21324f2dc` | `crates/fe-gpui/src/file_viewer.rs`, `file_viewer/pane_item.rs`, `crates/fe-workbench/src/{pane.rs, large_file_edit_tests.rs}` |
| T2319 part 2, GPUI-free records | `722880729` | `crates/fe-workbench/src/{csv_records.rs, lib.rs, tests/csv_records.rs, tests/mod.rs}` |
| T2319, CSV table mode | `07de8dc37` | `crates/fe-workbench/{l10n/en-US/commands.ftl, l10n/en-US/csv.ftl, src/command_catalog_tests.rs, src/csv_table.rs, src/l10n.rs, src/lib.rs, src/tests/csv_table.rs, src/tests/mod.rs, src/workbench_commands.rs}`, `docs/user/src/reference/commands.md` |
| T2320, CSV table view | `8a71ac5ef` | as T2319, plus `src/typed_command_ids_tests.rs` |

| Id | Size | What | Scope (exact paths) | Depends on | Host |
|---|---|---|---|---|---|
| **L1** | m | **The styler crate** (§2): `fe-logstyle` with `LineStyler`, `Span`, `LineFacts`, the generic pass (`regex::bytes`, Unicode off), the JSON-lines and logfmt lexers with the key roles, the 8 KiB cap and slice styling, the per-row style cache and the 2 ms frame budget (`Budget`, shared by L3 and L4), generic and structured detection over the byte-bounded sample (§3's rules for those two layers), and the `log.*` aliases in fe-syntax. A `line_cost` example records §2's table in PERF.md. Criteria: each token kind on fixtures; a 64 KiB line under 2 ms in release; a budgeted pass over 60 token-dense 64 KiB slices stops at 2 ms and resumes where it stopped; spans sorted, non-overlapping and on char starts for invalid UTF-8 input; every `log.*` name resolves through `Highlight::from_capture`. | `Cargo.toml`, `Cargo.lock`, `PERF.md`, `crates/fe-logstyle/Cargo.toml`, `crates/fe-logstyle/src/lib.rs`, `crates/fe-logstyle/src/generic.rs`, `crates/fe-logstyle/src/structured.rs`, `crates/fe-logstyle/src/detect.rs`, `crates/fe-logstyle/examples/line_cost.rs`, `crates/fe-logstyle/tests/generic.rs`, `crates/fe-logstyle/tests/structured.rs`, `crates/fe-syntax/src/highlight.rs`, `crates/fe-syntax/tests/log_aliases.rs` | — | Linux-OK |
| **L2** | m | **lnav's catalogue** (§3): the 79 files vendored at `e985aab` with `UPSTREAM`, `formats.rs`, the loader for the used fields, `lnav-patches.json` with all 15 + 2 rewrites, catalogue detection with thresholds, the lazy background compile, and the attribution. Criteria: all 295 regex-format samples match their format and level, less any listed `skipped` (target none); each of the 15 JSON formats, from the 4 samples and one fixture line each, is detected as itself with its mapped level; a 64 MiB newline-free file is sampled with at most 1 MiB read; the patch test catches a changed upstream; no file in the negative corpus is detected; `notice.rs` passes with BSD-2-Clause; binary size before and after in PERF.md. | `crates/fe-logstyle/Cargo.toml`, `Cargo.lock`, `crates/fe-logstyle/formats/lnav/**`, `crates/fe-logstyle/formats/lnav-patches.json`, `crates/fe-logstyle/src/formats.rs`, `crates/fe-logstyle/src/catalogue.rs`, `crates/fe-logstyle/src/detect.rs`, `crates/fe-logstyle/src/lib.rs`, `crates/fe-logstyle/tests/lnav_samples.rs`, `crates/fe-logstyle/tests/lnav_patches.rs`, `crates/fe-logstyle/tests/detect_catalogue.rs`, `crates/fe-logstyle/tests/fixtures/json_formats/**`, `THIRD_PARTY.md`, `NOTICE`, `LICENSES/BSD-2-Clause.txt`, `crates/fastedit/tests/notice.rs`, `PERF.md` | L1 | Linux-OK |
| **L3** | m | **Log mode in the editor** (§6): `log_mode.rs` with the `DecorationProvider`, entry by name and by content (off the UI thread, `REST` as csv_table), `log.toggle_log_mode`, entry colours for error and warning, and the `log` key-context flag. Criteria: a `.log` opens styled; a Plain Text log is detected; a `.rs` file isn't; toggling clears and restores the decorations; styling a frame of 60 rows stays under 2 ms. | `crates/fe-workbench/Cargo.toml`, `Cargo.lock`, `crates/fe-workbench/src/log_mode.rs`, `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/l10n.rs`, `crates/fe-workbench/l10n/en-US/log.ftl`, `crates/fe-workbench/l10n/en-US/commands.ftl`, `crates/fe-workbench/src/workbench_commands.rs`, `crates/fe-workbench/src/command_catalog_tests.rs`, `crates/fe-workbench/src/typed_command_ids_tests.rs`, `crates/fe-workbench/src/tests/log_mode.rs`, `crates/fe-workbench/src/tests/mod.rs`, `docs/user/src/reference/commands.md` | L1 | Linux-OK |
| **L4** | m | **Log mode in the viewer** (§6): the `highlights` closure in `file_viewer/element.rs` filled from `fe-logstyle` for the visible rows, entry by name and by content from the byte-bounded sample (`FileView::bytes`, never `rows_from`, §3), the toggle in the `FileViewer` context, entry colours, and the per-row style cache with the 2 ms frame budget. Criteria: the painted rows carry the level and token colours (as `painted_rows` records them in tests); an 8 KiB+ row is styled only over its slice, generic pass only; a frame of 60 token-dense 64 KiB rows spends at most 2 ms a frame styling and is fully styled within five frames; detecting a 64 MiB newline-free file reads at most 1 MiB; styling never reads past the visible rows plus §4's bound. | `crates/fe-gpui/Cargo.toml`, `Cargo.lock`, `crates/fe-gpui/src/file_viewer.rs`, `crates/fe-gpui/src/file_viewer/element.rs`, `crates/fe-gpui/src/file_viewer/log.rs`, `crates/fe-gpui/src/file_viewer/log_tests.rs`, `crates/fe-gpui/src/file_viewer/pane_item.rs`, `crates/fe-gpui/l10n/en-US/fe-gpui.ftl` | L1 | Linux-OK |
| **L5** | m | **Appends in fe-fileview** (§5): `FileView`'s atomic length, the kept 4 KiB head and tail, `check_growth` answering `Growth::Grew { len }` for an append and `Growth::Changed` for a rotation, `grow` dropping a stale-short last chunk, and `LineIndex::extend`; `check` and `Freshness` unchanged. Criteria: an append grows the view and index; a partial last line completes; truncation, `copytruncate`-then-regrow, a rename-and-create and an in-place rewrite are each `Growth::Changed`; `check` still answers `Freshness::Changed` for an append (a regression test of its contract, so the hex viewer and a viewer not in log mode still offer Reload); a 1000-iteration stress of appends and truncations never panics or misreads (as T-18's acceptance). | `crates/fe-fileview/src/lib.rs`, `crates/fe-fileview/src/stamp.rs`, `crates/fe-fileview/src/index.rs`, `crates/fe-fileview/src/source.rs`, `crates/fe-fileview/tests/append.rs`, `crates/fe-fileview/examples/append_check.rs`, `PERF.md` | — | Linux-OK |
| **L6** | m | **Follow mode in the viewer** (§5): a log-mode viewer calling `check_growth` and growing in place on `Grew`, the rotation reopen with its notice, follow on, off and back on, the Following pill, the 1 s poll while following, and watcher events routed to viewer tabs. Criteria: appends to a log-mode viewer show without a banner; a viewer not in log mode still offers Reload on growth; scrolling up stops following and End restarts it; a rotation reopens and says so; the pill toggles. | `crates/fe-gpui/src/file_viewer.rs`, `crates/fe-gpui/src/file_viewer/pane_item.rs`, `crates/fe-gpui/src/file_viewer/follow_tests.rs`, `crates/fe-gpui/l10n/en-US/fe-gpui.ftl`, `crates/fe-workbench/src/disk_sync.rs`, `crates/fe-workbench/src/pane.rs`, `crates/fe-workbench/src/tests/viewer_follow.rs`, `crates/fe-workbench/src/tests/mod.rs` | L4, L5 | Linux-OK |
| **L7** | m | **Appends and follow in the editor** (§5): the append fast path in `disk_sync.rs` through `FsHost::open_read` over the line-start window, `Buffer::reload_tail` and `EditorModel::reload_tail` (revalidate, replace the suffix, adopt as saved), `Origin::Host("disk")`, no local-history entry for an append, follow in a log-mode editor with the same pill. Criteria: an append to a 100 MiB clean buffer costs under 5 ms on the UI thread (today 56 ms on argon); repeated appends leave an untouched buffer clean with no prompt; a CRLF log takes the fast path every time; `\r` then `\n` split across appends gives one line break; a character split across the old end decodes whole; a file under 4 KiB; a buffer edited between check and landing is refused and checked again; Ctrl+Z after appends undoes the user's own edit; a non-append change still reloads as today; the remote host falls back to the whole-file path. | `crates/fe-buffer/src/buffer.rs`, `crates/fe-buffer/tests/reload_tail.rs`, `crates/fe-workbench/src/disk_sync.rs`, `crates/fe-workbench/src/log_mode.rs`, `crates/fe-workbench/src/tests/log_append.rs`, `crates/fe-workbench/src/tests/mod.rs`, `crates/fe-editor/src/disk.rs`, `crates/fe-editor/src/append_tests.rs` | L3, L6 | Linux-OK |
| **L8** | m | **Multi-line entries** (§4): heads and continuations from the format, level and colour inherited, the bounded backward scan (256 KiB or 4096 lines) cached per snapshot and top row, the `↑` mark at the bound, fold candidates and Fold All in the editor, entry moves, and the on-demand entry-start bitmap with its key and transitions. Criteria: a stack trace under an ERROR is coloured as error from mid-screen; past the bound the mark shows; a fold spans the trace; the bitmap is 1 bit a row; an append extends it, while a rotation, a format change and a mid-file edit each rebuild it to the right bits; a build whose key went stale while it ran is discarded. | `crates/fe-logstyle/src/entries.rs`, `crates/fe-logstyle/src/lib.rs`, `crates/fe-logstyle/tests/entries.rs`, `crates/fe-workbench/src/log_mode.rs`, `crates/fe-workbench/src/tests/log_entries.rs`, `crates/fe-workbench/src/tests/mod.rs`, `crates/fe-gpui/src/file_viewer/log.rs`, `crates/fe-gpui/src/file_viewer/element.rs`, `crates/fe-gpui/src/file_viewer.rs`, `crates/fe-gpui/src/file_viewer/entries_tests.rs` | L2, L3, L4 | Linux-OK |
| **L9** | s | **The status item and format picker** (§3, §6): "Log: *format*" in the editor (host item) and the viewer (`status_items`), the `Spinner` while detecting, `log.select_format` and its `Picker`, and `log_formats` in `LanguageChoices`. Criteria: a pick restyles at once and survives a restart; Auto Detect forgets it; Off is remembered; an old `languages/<key>.toml` still parses. | `crates/fe-config/src/language_choices.rs`, `crates/fe-config/tests/log_format_choices.rs`, `crates/fe-workbench/src/log_format_picker.rs`, `crates/fe-workbench/src/log_mode.rs`, `crates/fe-workbench/src/status_bar.rs`, `crates/fe-workbench/src/lib.rs`, `crates/fe-workbench/src/workbench_commands.rs`, `crates/fe-workbench/src/command_catalog_tests.rs`, `crates/fe-workbench/src/typed_command_ids_tests.rs`, `crates/fe-workbench/l10n/en-US/log.ftl`, `crates/fe-workbench/l10n/en-US/commands.ftl`, `crates/fe-workbench/src/tests/log_format_picker.rs`, `crates/fe-workbench/src/tests/mod.rs`, `crates/fe-gpui/src/file_viewer/pane_item.rs`, `crates/fe-gpui/src/file_viewer/log.rs`, `docs/user/src/reference/commands.md` | L3, L4 | Linux-OK |
| **L10** | s | **User, lnav-installed and extension formats** (§3): `<config_dir>/log-formats/`, `~/.lnav/formats/installed/` behind `logs.lnav_formats`, the declarative `log_formats` kind, the caps, and uncompilable patterns reported. Criteria: a user format overrides a built-in; a look-ahead pattern is skipped and reported, the rest of the format loads; an extension's formats are detected; a 65-regex format is refused. | `crates/fe-logstyle/src/user.rs`, `crates/fe-logstyle/src/lib.rs`, `crates/fe-logstyle/tests/user_formats.rs`, `crates/fe-config/src/settings.rs`, `crates/fe-config/settings.schema.json`, `crates/fe-config/settings-template.toml`, `crates/fe-config/tests/logs_setting.rs`, `crates/fastedit/src/config.rs` | L2 | Linux-OK |

**Not depended on:** any remote card (the remote viewer and remote follow are
out, §7), T2297's perf corpus (its 1M-line log would suit L1's and L7's
measurements, but they generate their own), and T1705 (no panels).

**Watch for, from earlier lanes:** a new command shifts the command counts in
fe-workbench's catalogue tests (in L3's and L9's scopes) and possibly in fe-gpui
and fe-editor tests outside them. A new crate's `Cargo.lock` entry follows the
workspace version after each rebase. New `src/` test files must be declared
from an existing test module (`tests/mod.rs`, or a `#[cfg(test)] mod` line in
`file_viewer.rs`, both in scope above).

**Order.**

1. **L1 and L5** at once: no dependencies, different crates.
2. **L2, L3 and L4** once L1 lands, in parallel. Their scopes don't meet.
3. **L6** once L4 and L5 land. **L7** once L3 and L6 land.
4. **L8** once L2, L3 and L4 land. **L9** once L3 and L4 land. **L10** once L2
   lands.

**Decision:** ten cards, eight m and two s. All are Linux-OK: no screenshot
goldens are needed, since colours are checked through painted rows and
decorations. L1 and L5 can be filed first on approval.

## Open questions for the user

1. **Q1, theme names** (§2): keep the `log.*` names as aliases of existing
   colours (proposed), or later promote them to real vocabulary with their own
   colours in every theme?
2. **Q2, viewer folding** (§4): is folding multi-line entries in the
   read-only viewer worth its own m card after v1?
3. **Q3, lnav-installed formats** (§3): read `~/.lnav/formats/installed/` by
   default (proposed), or only when the user turns it on?
4. **Q4, entry by directory** (§6): should any file under a `log` or `logs`
   directory enter log mode by name (proposed), or only the listed extensions
   and names?

**Decision:** this record is **approved (12-17)**, as proposed. L1 and L5 are
filed first, and the rest follow §9's order.

### The user's answers (12-17)

1. **Q1:** the `log.*` names are aliases of existing theme colours, as
   proposed. L1 adds them to fe-syntax's `ALIASES`.
2. **Q2:** v1 has no folds in the read-only viewer, as §4 says. Viewer
   folding is undecided and has no card.
3. **Q3:** lnav-installed formats (`~/.lnav/formats/installed/`) are read by
   default, as proposed (L10).
4. **Q4:** Plain Text files under a `log` or `logs` directory enter log mode
   by name, as proposed (L3).
