---
task_uid: "01ma16ktzjfh683rywp7wcc7qq"
task: "T548"
rev: 1
type: "docs"
complexity: "m"
criteria:
  - id: "C1"
    text: "C1 docs/decisions/\u003clane\u003e-log-viewer.md exists with the nine sections in the spec, each ending in a decision or a named open question, and §2 says why not tree-sitter."
    required: true
    manual: false
  - id: "C2"
    text: "C2 §3 records lnav's licence (BSD-2-Clause, holder, commit checked) and its compatibility with Apache-2.0 and deny.toml, names lnav's formats as the catalogue (or says plainly why not and falls back to hand-written ones), lists the attribution files the import changes (THIRD_PARTY.md, NOTICE, LICENSES/BSD-2-Clause.txt, crates/fastedit/tests/notice.rs), gives the format and regex counts, and decides how patterns Rust regex can't compile are handled."
    required: true
    manual: false
  - id: "C3"
    text: "C3 §4 and §5 give the bounded backward scan's limit, the append check (what's checksummed, and its cost), the rotation rule, follow mode's rules and the editable path's per-append cost, each marked measured (with what on) or estimated."
    required: true
    manual: false
  - id: "C4"
    text: "C4 §9 lists s/m cards only, each with depends-on by letter, Linux-OK or Mac-only and exact scope paths drawn from the named precedent commits, with new tests in new files."
    required: true
    manual: false
---

# Design a log viewer mode: line-local formatting over FileText and buffers, lnav's format catalogue with detection, multi-line entries, appended files and follow mode (docs/decisions/<lane>-log-viewer.md) (Mac T2550)

## Ask

The user asked: "Can we add a log viewer mode that can read a huge file that parses the diverse set of log files out there with formatting. We should support massive files with line-level formatting only but we could have cases where a log line extends multiple lines like an exception in a java log. How do we handle the hundreds of different log formats out there? And the fact the file is constantly being appended to."

User steer (decided): the format catalogue uses **lnav's format definitions** (https://github.com/tstack/lnav, `src/formats/*.json`), conditional only on the licence check. The drafter's check found it compatible (see "Facts found while drafting"), so the doc records lnav as the choice and says what the import must carry for attribution. If the doc's author finds otherwise, it says so plainly and falls back to hand-written definitions in lnav's schema.

## Deliverable

`docs/decisions/<lane>-log-viewer.md`, a design proposal modelled on docs/decisions/kg1gmjce2n-plugin-viewers.md (T1956): a status line reading **proposed**, the user (Daryl Robbins) as approver, short answers first, then numbered sections, each ending in a decision or a named open question. It is the only change: no code, no Cargo, no fixtures, and no card filed by this card. Measure where it's cheap (a scratch crate outside the repo, or an example run and then deleted), and say for each number whether it was measured, and on what, or estimated.

Sections:

1. **What was read, and the non-goals.** Read: docs/decisions/mmap-read-only.md, qmzq9ejt4j-read-only-display.md; docs/specs 2gr2f5grvf (T398 viewer tab), pz0fsftasb (T269 line index), xrv2d629cv (ViewerModel), ftfj52y1kr (T568 find); crates/fe-fileview (lib.rs, index.rs, source.rs, stamp.rs); crates/fe-gpui/src/file_viewer.rs and file_viewer/element.rs; crates/fe-workbench/src/loader.rs (`LARGE_FILE_BYTES` = 512 MiB), disk_sync.rs, csv_table.rs (T2319), language_picker.rs, status_bar.rs; crates/fe-editor/src/decorations.rs; fe-buffer `Buffer::reload`. Non-goals: no editing in the read-only viewer, no log shipping, querying or SQL (lnav's SQLite layer), no network sources.
2. **Formatting layers.** All line-local and stateless, so they run on the visible rows only, over fe-fileview's `FileText` and over an ordinary buffer alike. Define one GPUI-free styler interface (a line in, styled ranges with theme highlight names out) and its home crate. (a) A generic highlighter: timestamps in common shapes (ISO 8601, RFC 3339, syslog `Mmm dd hh:mm:ss`, epoch, `dd/Mon/yyyy:…` access log), level words, numbers, quoted strings, UUIDs, IPv4/IPv6, URLs, paths, hex. (b) Structured lines: JSON lines and logfmt, with common key names (`ts`/`time`/`@timestamp`, `level`/`lvl`/`severity`, `msg`/`message`, `logger`, `caller`, `err`/`error`, `trace_id`/`span_id`). (c) The declarative catalogue from lnav (§3). How a line's styles reach the theme: the existing highlight names (`DecorationKind::Foreground`), and any new `log.*` tokens. A per-line cost budget, measured on long lines (a 64 KiB line) with a cap past which a line gets only the generic pass. **Why not tree-sitter:** say why (whole-document parse over a rope vs sparse `FileText` at multiple GB; formats are per-line regexes; no incremental benefit on appends; hundreds of grammars). Note T2271 maps `.jsonl`/`.ndjson` to the JSON grammar today, and say what log mode does to that.
3. **The format catalogue: lnav's formats.** The licence finding and the attribution the import needs (below). The shape of lnav's format schema and which fields v1 uses (regex with named captures, `level-field` and `level` mapping, `timestamp-field`, `body-field`, `opid`, `value` kinds, `highlights`, `file-type: json` with `line-format`, `multiline`, `sample`) and which it ignores. The regex dialect: lnav uses PCRE2. Rust `regex` has no look-around, atomic groups or possessive quantifiers. Decide among: skip and list the patterns it can't compile, rewrite them by hand (a small patch file, credited), or add `fancy-regex` (not in Cargo.lock today; deny/licence/size). How the vendored files are pinned (commit), refreshed and tested (lnav's 299 `sample` lines as golden tests). Detection: score the first ~1000 lines (or first 1 MiB) against every format, the generic and structured layers as fallbacks, with a threshold; compile cost and where it runs (off the UI thread, lazily). A status-bar override persisted per file, reusing the language picker's per-file memory (`fe_config::language_choices`) or saying why it can't. User-added formats (a config directory in lnav's schema, and perhaps lnav's own `~/.lnav/formats/installed`), and plugin-added formats as a data-only manifest contribution (docs/decisions/dqsjfernkt-plugins-stage-3.md).
4. **Multi-line entries (Java stack traces).** A format's head-line pattern defines entry starts; a line that doesn't match the head is a continuation and inherits its entry's level and colour. Showing a screen starting mid-entry: a bounded backward scan from the top visible row (how many lines or bytes, and what's drawn when the bound is hit). Folding an entry, in the editor (`EditorModel::fold`/`fold_all`) and in the viewer (which has no folds today: say what that costs). An optional background entry-start index for fold-all and entry navigation, its memory beside the line index's 8 bytes per 64 rows.
5. **Appended files.** Today `FileView` reads only to its recorded length, `FileView::check` turns any length change into `Freshness::Changed`, and the viewer re-stats every 2 s (`CHECK_INTERVAL`) and offers Reload. Design: on a change, if the size grew and a checksum of the bytes before the old EOF still matches (which bytes: the last chunk, a sampled set; cost), extend the view and the line index from the old EOF in place. A shrink or a changed prefix is a rotation: reload, with a notice. Follow mode: pinned to the bottom while at the bottom, scrolling up breaks it, End re-engages it, with a status-bar pill. A partial last line (no trailing `\n`) and how it's redrawn when completed. Events: fe-project's watcher (`FsChange`) plus a ~1 s poll fallback. Remote windows through `FsHost` (`stat`, `open_read`/`ReadAt`): say whether the large-file viewer works in a remote window today and what follow needs. The editable buffer path below 512 MiB: `disk_sync.rs` reloads a clean buffer by reading the whole file and diffing (`Buffer::reload`, `differing_ranges`). Measure that per append at 10, 100 and 400 MiB and decide whether it needs an append fast path, and what undo history does with a stream of reloads.
6. **Entering log mode and where it applies.** By `.log` (and `.log.1`, `*.out`, `catalina.out`, `syslog`, …), by content detection, and by a command (`Log: Toggle Log Mode`, as `CSV: Toggle Table Mode` is in csv_table.rs). Whether it is a language (an entry in Change Language Mode, `language.select`) or a mode over Plain Text, and how the status bar shows the format. Decide whether it applies to both the editable buffer below 512 MiB and the read-only viewer at or above it (recommended: both, one styler). Reuse what exists (AGENTS.md "Reuse before you write", docs/components.md): `Picker`, status bar items, `DecorationProvider`, the viewer element's style runs ("nothing here sets one yet"), and `Spinner` for detection in progress.
7. **Out of v1 (list only).** Level filter, filter-in view, jump to timestamp, multi-file merge by time, lnav's SQL, and anything else the doc cuts.
8. **Security and limits.** A hostile log: pathological regexes (Rust `regex` is linear; `fancy-regex` is not), huge lines, invalid UTF-8, terminal escape sequences in the text (shown, never interpreted), user/plugin formats with catastrophic patterns.
9. **Proposed card breakdown.** s or m cards only (no l or xl), each landable alone, joined by depends-on, each with Linux-OK or Mac-only, criteria in a sentence, and exact scope paths taken from the closest landed precedents: `git show --stat` of 7c6f9264d (T241 fe-fileview), 973384cf2 (T269 line index), 700bc618f (T271 FileText), 578d5b367 (T397 viewer reload banner), 4fb482fc9 (T398 viewer tab), 21324f2dc (T399), 722880729 (csv_records, GPUI-free), 07de8dc37 (T2319 CSV table mode), 8a71ac5ef (T2320). New tests go in new files. A starting point the doc may revise:
   - L1 (m) GPUI-free styler crate: generic highlighter plus JSON lines and logfmt, tests in new files.
   - L2 (m) lnav catalogue import with detection and the attribution files (below). Depends on L1.
   - L3 (m) Log mode in the editable editor: a `DecorationProvider`, entry by extension, detection and command, the status item and format picker, per-file override. Precedent: csv_table.rs. Depends on L1.
   - L4 (m) Log mode in the read-only viewer: style runs on visible rows in file_viewer/element.rs. Depends on L1.
   - L5 (m) fe-fileview appends: grow in place after a prefix check, `LineIndex` extended from the old EOF, rotation reloads. Linux-OK.
   - L6 (m) Follow mode in viewer and editor, the pill, the editable path's append handling. Depends on L5.
   - L7 (m) Multi-line entries and entry folding. Depends on L2 (and on L4 for the viewer).
   - L8 (s) User and plugin formats. Depends on L2.

## Facts found while drafting (verify and cite in the doc)

- **lnav's licence:** BSD-2-Clause (`LICENSE`, "Copyright (c) 2009-2025, Timothy Stack", checked at lnav e985aab, 2026-12-13). The format files carry no licence of their own, and its README says they're compiled into lnav, so the repo licence covers them. BSD-2-Clause is on deny.toml's allow list, and is compatible with shipping inside an Apache-2.0 app. Its one condition for binary distribution is reproducing the copyright, the conditions and the disclaimer in the documentation. The vendored JSON is data, not a crate, so cargo-deny never sees it: the repo's own attribution tests are the gate.
- **Attribution the import needs (L2's scope):** a THIRD_PARTY.md section for the vendored data, modelled on "Shipped CDLA-Permissive-2.0 data", giving the path, the upstream commit, BSD-2-Clause and any patched patterns. A NOTICE entry naming lnav and its copyright. `LICENSES/BSD-2-Clause.txt` with lnav's text. `crates/fastedit/tests/notice.rs` taught BSD-2-Clause (`license_ids` knows only Apache-2.0, MIT, ISC and OFL-1.1, and `repo_files` lists the licence texts it loads), so the new text is checked to ship. `third_party.rs` only reads `.rs`/`.scm` headers: a Rust loader adapted from lnav's C++ (the logfmt parser, say) would need an "Adapted from" header and a copied-code row. Grammar-style credit (T1463: the row's licence cell, not copied-code rows) doesn't fit data under `crates/`.
- **Count:** 79 format files, 79 formats, 147 regexes, 15 JSON-lines formats (`file-type: json`), 11 with `multiline: false`, and 299 sample lines.
- **Dialect (measured, Rust regex 1.13.2 and fancy-regex 0.11.0, release build on the M3 Max under lane load):** 132 of 147 compile with Rust `regex`. 13 need look-ahead and fancy-regex compiles them; `vmw_log/vum-log4cpp` uses a flag Rust `regex` rejects and fancy-regex accepts; `robot_fwk_log/op` fails in both (an invalid character class). Every pattern uses `(?<name>…)` captures, which Rust `regex` supports. Compiling all 132 took 365–617 ms (the slowest single pattern about 110 ms: Unicode `\w`/`\d`), so compile lazily and off the UI thread. A `RegexSet` of all 132 exceeds the default 10 MiB size limit; raised, it builds in 1.2 s and then scores 1000 lines in 3 ms. Testing each regex in turn takes 116 ms. Captures with one regex on 100 lines took 0.36 ms.
- **Existing behaviour:** fe-fileview never reads past the recorded length, and any change is `Changed`, then the banner and Reload (`file_viewer.rs`, `CHECK_INTERVAL` 2 s). The viewer element supports style runs but sets none. `disk_sync.rs` reloads clean buffers through `FsHost` on watcher batches. `Buffer::reload` diffs into one edit, so an append becomes one insert at the end, but the whole file is read and compared first.

## Criteria

- C1 docs/decisions/<lane>-log-viewer.md exists with the nine sections above, each ending in a decision or a named open question, and §2 says why not tree-sitter.
- C2 §3 records lnav's licence (BSD-2-Clause, holder, commit checked) and its compatibility with Apache-2.0 and deny.toml, names lnav's formats as the catalogue (or says plainly why not and falls back to hand-written ones), lists the attribution files the import changes (THIRD_PARTY.md, NOTICE, LICENSES/BSD-2-Clause.txt, crates/fastedit/tests/notice.rs), gives the format and regex counts, and decides how patterns Rust `regex` can't compile are handled.
- C3 §4 and §5 give the bounded backward scan's limit, the append check (what's checksummed, and its cost), the rotation rule, follow mode's rules and the editable path's per-append cost, each marked measured (with what on) or estimated.
- C4 §9 lists s/m cards only, each with depends-on by letter, Linux-OK or Mac-only and exact scope paths drawn from the named precedent commits, with new tests in new files.
- C5 The status line says proposed and names the user as approver; no implementation card is filed, and no file outside docs/decisions/ changes.

## Out of scope

Any Rust, Cargo, fixture or vendored-format change; filing the breakdown cards; lnav's SQL and query features.

## Conflicts and related

Docs only; no conflict with running work. Related: T400 (inbox action: hands-on check of the large-file viewer); T2297 (blocked: its perf corpus writes a 1M-line log, usable for §5's measurements); T2271 (done: `.jsonl`/`.ndjson` open as JSON, see §2). No log-viewer, follow or tail card exists in any state.
