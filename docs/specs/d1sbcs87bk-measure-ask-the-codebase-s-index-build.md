---
task_uid: "01m9cd7hxqb27jw0d1sbcs87bk"
task: "T2438"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo bench -p fe-nav --bench nav runs the group 'code search 10k files' with build default threads, query 3 words, query rare identifier and query 8 words, and prints CodeIndex stats and peak RSS growth"
    required: true
    manual: false
  - id: "C2"
    text: "PERF.md § Navigation has a Code search subsection with the measured rows and stats, marked over target (approx_bytes vs 80 MB, a 3-word query vs 20 ms; numbers taken under load) and naming the tuning cards T2482 and T2483; perf-budgets.toml and BENCH_CASES are not changed (T2484 budgets the cases after tuning)"
    required: true
    manual: false
  - id: "C3"
    text: "fastedit tests the_shipped_budgets_parse_and_budget_everything_perf_measures and every_bench_case_a_budget_can_name_is_one_its_bench_reports pass"
    required: true
    manual: false
---

# Measure Ask the Codebase's index: build time, query latency and memory on the 10,000-file nav corpus, recorded in PERF.md with budgets

# Measure Ask the Codebase's index: build time, query latency and memory on the 10,000-file nav corpus, with budgets

Part 4 of 7 of Ask the Codebase. This card measures `CodeIndex` (card 03)
the way T108 measured the symbol index. It adds the cases to fe-nav's
criterion bench, records the numbers in PERF.md § Navigation, and puts
budgets in `perf-budgets.toml` at +20%. It runs on the M3 Max that
PERF.md's numbers come from, so it's a Mac card.

## What to build

- In `crates/fe-nav/benches/nav.rs`, on the corpus it already generates (100
  folders of 100 Rust-like files; `generate`, `:132`), a group
  `code search 10k files`:
  - `build default threads`: `build_chunks` into a fresh `CodeIndex`, then
    `finish`;
  - `query 3 words`: `search("where do we update the frame", default)`. The
    corpus's doc comments say "Update the {w} before the next frame"
    (`nav.rs:124`), so this matches thousands of chunks, the worst case;
  - `query rare identifier`: `search("rare_needle_fn", default)`;
  - `query 8 words`: a long question.
- After the build, print `CodeIndex::stats()` (files, chunks, terms,
  postings, `approx_bytes`) and the peak RSS growth with the existing
  `peak_rss` (`nav.rs:162`), as the symbol rows do.
- PERF.md § Navigation (`PERF.md:1246`): a "Code search (Ask the
  Codebase)" subsection with the stats, the peak RSS, and a table of the
  four cases (median, with fastest in brackets, as that section's table
  does). Add a sentence comparing them to the symbol index's build (2.08 s)
  and `approx_bytes` (63.5 MB).
- `perf-budgets.toml`: `[bench."code search 10k files/…"]` entries with
  `bench = "fe-nav/nav"` and `fastest_ms` at the measured fastest +20%,
  rounded, each with its PERF.md `row`, in the file's layout (one field per
  line; `scripts/bench-budgets.sh` parses it line by line). Add an
  `fe-nav/nav` row with the four case ids to `BENCH_CASES` in
  `crates/fastedit/src/perf_budgets.rs:60-112`; an unknown budget key is an
  error there.
- **Stop rule:** if `approx_bytes` is over 63.5 MB (the symbol index's on the
  same corpus), or a 3-word query's fastest is over 20 ms, don't tune
  inside this card. Record the numbers, mark the card blocked with them, and
  the lead decides (shrink postings, or cap body words).

Measure with other lanes quiet where possible, and compare fastest samples
(the repo's bench-under-load practice).

## Files

- `crates/fe-nav/benches/nav.rs`
- `PERF.md`
- `perf-budgets.toml`
- `crates/fastedit/src/perf_budgets.rs` (`BENCH_CASES`)

## Precedent

T108 "Measure fe-nav: index build time and memory, and go-to-def, references
and symbol latency" (`0636a11df`), which touched `benches/nav.rs` and
`PERF.md`. The perf-budgets
entries for `fe-project/finder` (`perf-budgets.toml:99-110`) are the model
for budgets.

## Reuse

`nav.rs`'s corpus generator, `peak_rss` and `no_cancel`: extend the bench,
don't start a second one.

## Tests

- `cargo bench -p fe-nav --bench nav -- "code search"` runs the four cases.
- `scripts/bench-budgets.sh` passes with the new entries.
- fastedit tests `perf_budgets::tests::the_shipped_budgets_parse_and_budget_everything_perf_measures`
  and `every_bench_case_a_budget_can_name_is_one_its_bench_reports` pass.

## Implementation notes

- Extended `crates/fe-nav/benches/nav.rs`, reusing its corpus generator,
  `peak_rss` and `no_cancel`. Code index memory is measured in a child process
  (the bench re-run with `FE_NAV_CODE_RSS_ROOT`), because the peak RSS never
  falls after the symbol index's build.
- Over target, recorded in PERF.md § Code search. Per revision 2,
  `perf-budgets.toml` and `BENCH_CASES` are unchanged (T2482 and T2483 tune,
  T2484 budgets).
- Likely query costs, read from the code and not profiled: `CodeIndex::search`
  runs `name_matches`, which allocates, for each distinct matched name (about
  300,000 when `fn` matches) and compares paths in `keep`.
