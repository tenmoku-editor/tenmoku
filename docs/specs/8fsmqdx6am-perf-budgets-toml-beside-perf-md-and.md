---
task_uid: "01m916zmqjwtrc5x8fsmqdx6am"
task: "T816"
rev: 8
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "perf-budgets.toml budgets startup (cold and warm, launch to file shown), keystroke to presented frame p50 and p99 (small and 10k-line files), smooth and jump scroll p99 interval and missed vsyncs per 600 frames (0 for smooth), project tree open, Cmd-P over 100k paths, project search over 40 MB, memory at file shown and settled, and animations (at most 200 ms, no frame over 12.5 ms); each value names its PERF.md row and is that number plus about 20%, rounded"
    required: true
    manual: false
  - id: "C2"
    text: "tenmoku --perf \u003cfile\u003e --budgets perf-budgets.toml prints each measured value beside its budget and exits non-zero naming every one over; --perf --json \u003cout\u003e writes the measured values under the same keys; without either flag the output is as today"
    required: true
    manual: false
  - id: "C3"
    text: "perf_budgets tests: the shipped perf-budgets.toml parses, every key is one --perf measures or one a named criterion bench reports, an unknown key is an error, and a measured set over one budget fails naming only that one"
    required: true
    manual: false
  - id: "C4"
    text: "scripts/bench-budgets.sh compares the criterion benches' fastest samples (target/criterion) with the file's bench budgets; scripts/test-bench-budgets.sh checks it on fixture sample.json files, over and under"
    required: true
    manual: false
  - id: "C5"
    text: "PERF.md says where the budgets live, which machine they are for (the M3 Max), and that raising one needs a decision-file note"
    required: true
    manual: false
  - id: "C6"
    text: "Animations end by a signal, not a gap (review h6dhe5 F1): kiln-ui motion's Tween::sample records, in an app-wide marker readable through a pub kiln-ui function, whether a tween was drawn still running and when one finished (kiln comments name no app crate); --perf measures an animation from the first frame drawn with a tween running to the first frame in which it is done, with no 200 ms cut-off, so a stall of any length inside it counts toward animation.frame_max_ms and animation.longest_ms; a test drawing a tween stalled 300 ms between two frames reports frame_max_ms \u003e= 300 and longest_ms covering the stall, and repaints with no tween running (a caret blink, two unrelated redraws) are no animation; the gap heuristic and its Known limit are removed from the spec"
    required: true
    manual: false
  - id: "C7"
    text: "One run's numbers only (review F9): before Criterion runs a keystroke case, the bench removes that case's new/sample.json and new/percentiles.json, and after Criterion returns it writes percentiles.json only if a sample.json exists again (written by this run), failing the bench naming the case otherwise, so --discard-baseline or a failed sample write fails instead of pairing with an older file; scripts/test-bench-budgets.sh covers a percentiles.json left beside a sample.json from another run (rejected) and a case with no sample.json (fails)"
    required: true
    manual: false
---

# perf-budgets.toml beside PERF.md, and tenmoku --perf --budgets / scripts/bench-budgets.sh fail naming every number over budget (T2122 §1) (Mac T2293)

# Budgets written down (T2122 §1)

Parent spec: T2122 §1. The criterion benches and `tenmoku --perf` print
numbers, and nothing asserts them. The first budgets come from PERF.md's
current M3 Max numbers plus about 20%. T409 may refresh those numbers later.
The budgets are for that hardware: the GitHub nightly compares runs with each
other (next card), and the real-hardware nightly checks these budgets.

The big-and-hostile corpus budgets come in their own card, once they're
measured.

## Implementation notes

- **Keys.** `[perf]` keys are the constants in
  `crates/fastedit/src/perf_budgets.rs` (`PERF_KEYS`), which `perf.rs` records
  and `--json` writes; `[bench]` keys are criterion full ids, each naming its
  bench (`bench = "<crate>/<bench>"`). The tests check each bench key against
  the bench's source: its `benchmark_group` and a case literal (or the
  `format!` string that makes it).
- **Cold or warm.** One `--perf` run is one launch, so it records
  `startup.cold.file_shown_ms` when reaching `main` took over 50 ms (macOS
  checking a newly written executable: 140-280 ms, against 6-9 ms warm), and
  `startup.warm.file_shown_ms` otherwise. `--budgets` lists the other as not
  measured, which doesn't fail.
- **Keystroke p50/p99.** Criterion's samples for the keystroke bench are
  batches of 8-400 keystrokes, so no p99 can be had from `sample.json`. The
  scope gained `crates/fe-gpui/benches/keystroke/main.rs`, which now writes
  the total's p50/p99 to `percentiles.json` in each case's criterion
  directory, and `bench-budgets.sh` checks those; every other bench budget is
  a `fastest_ms`, checked against the fastest sample.
- **Animations** (C6, after review h6dhe5 F1). kiln-ui's `Tween::sample`
  notes each frame drawn with a tween running, per window, in a bounded
  app-thread log (`KEPT_TWEEN_FRAMES`, 4096), closing the frame with an
  `on_next_frame` callback once its draw is over; the frame after the last
  one with a tween running is noted too, as done. `kiln_ui::take_tween_frames`
  returns them, with a count of any dropped. `perf.rs` `Animations` takes
  them each scroll and wrap frame and at the end: an animation runs from its
  first running frame to the first done frame, with no cut-off.
  `animation.longest_ms` is the longest, `animation.frame_max_ms` the
  longest interval inside one; repaints with no tween are none. Frames
  dropped before they were read fail `--budgets`. The 250 ms timing drain
  of rounds 2 and 3 is gone, so idle is measured as before (h6dhe5 F7).
  The budgets are C1's limits (200 ms, 12.5 ms), not a number plus 20%.
  kiln-ui's `lib.rs` joined the scope for the re-export. Review fkr17b: each
  `TweenFrame` names its window and `Animations` tracks each window apart
  (F10); one still running at the end is measured to it and fails
  `--budgets` (F8).
- **Unmeasured values fail** (fkr17b F11): `Check::missing` lists budgeted
  keys with no value; only a startup whose other launch was measured is
  exempt.
- **One run's numbers only** (C7; fkr17b, 8sh6ps and yhrx14 F9): the
  pairing rests on file lifetimes. When a keystroke case first runs (the
  bench closure's first call, so a filtered-out case keeps its files) the
  bench removes its `new/sample.json` and `new/percentiles.json`
  (`clear_results`); after criterion returns it writes `percentiles.json`
  only if a `sample.json` exists again, and panics naming the case
  otherwise (`--discard-baseline`, or a sample write criterion only
  logged). Criterion copies `new` to `base` after the analysis, so the
  comparison with the last run is kept. As a second guard it copies that
  `sample.json`'s `times` in as `sample_times`. bench-budgets.sh exits 2 on
  a `percentiles.json` with no `sample.json` beside it, reads one only
  beside the `sample.json` of the same full id and run, and marks a case
  UNREAD for any round without one, before rounds are combined. A `-- --test`
  run also clears the case, which then reads as missing until measured.
- **Budgets file layout** (jgjx8a F10): bench-budgets.sh reads
  `[bench."<id>"]` tables one field to a line, indented or not, with bare
  or quoted keys and headers spaced as TOML allows; any other line (inline
  or dotted-key tables, multi-line values, `1e3` or `1_000`, an unknown
  field, a negative budget) stops it with exit 2 naming the file and line,
  so no budget the Rust parser reads is skipped. test-bench-budgets.sh
  covers an indented case over budget and each rejected layout.
- **Values unrounded** (F2): compared and written to JSON as measured;
  shown to 3 places, or in full where rounding would look within budget.
- **Bench keys** (F3): `BENCH_CASES` in perf_budgets.rs lists the cases a
  `[bench]` budget can name, per bench; anything else is a parse error, and
  the tests check each listed case against its bench's source.
- **Broken results** (F4, round 2 F5): bench-budgets.sh exits 2 naming a
  sample.json, benchmark.json or percentiles.json it can't read or that
  lacks a field, and when find can't read a dir under the results.
- **No PERF.md row** for the scroll interval p99 (budgeted from the 120 fps
  target row, 8.33 ms) or memory after settling (the 33 MB after-scrolling
  row, which comes later); the toml says so beside each.
- **CLI.** `Cli` is unchanged (ipc.rs builds one); `cli::parse` returns
  `PerfOptions` beside it. `--budgets`/`--json` without `--perf`, or without
  a path, exit 2 with their own messages (cli.ftl, in scope for them).
  perf_budgets.rs joins perf.rs in l10n-allow.toml as developer tooling.
- **Shared with bench-compare** (yhrx14 F10): the fastest sample is
  `fastest` in `scripts/criterion-fastest.jq` (a jq module, `-L scripts`),
  used by bench-compare.sh and bench-budgets.sh; bench-compare.sh now gets
  its validation too, exiting 2 naming a result it can't read. The fixture
  helper is `criterion_case` in `scripts/criterion-fixture.sh`, sourced by
  both scripts' tests; test-bench-compare.sh's case dirs are now named as
  criterion names them (`/` as `_`). `perf.rs`'s new `quantile` is the old `percentiles`
  closure, shared now by both.
