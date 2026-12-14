---
task_uid: "01m9hqgef2k5kgk7v8gag0p5aj"
task: "T2484"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "PERF.md § Code search has the re-measured stats, peak RSS and four rows (median, fastest), taken back to back with the Mac under its usual lane load (quiet runs are not available while lanes build), with the load average noted and the fastest samples used"
    required: true
    manual: false
  - id: "C2"
    text: "perf-budgets.toml budgets the four 'code search 10k files/…' cases at fastest +20% with bench fe-nav/nav, BENCH_CASES lists them, and scripts/bench-budgets.sh passes on that run"
    required: true
    manual: false
  - id: "C3"
    text: "fastedit tests perf_budgets::tests::the_shipped_budgets_parse_and_budget_everything_perf_measures and perf_budgets::tests::every_bench_case_a_budget_can_name_is_one_its_bench_reports pass"
    required: true
    manual: false
---

# Re-measure Ask the Codebase's index after tuning, and budget its four bench cases in perf-budgets.toml

# Re-measure Ask the Codebase's index after tuning, and budget its four bench cases in perf-budgets.toml

Ask the Codebase tuning, 3 of 3. This finishes T2438's C2 and C3, which
were left out when its measurement landed without budgets. Cards 1 (search)
and 2 (compact postings) do the tuning. This card runs on the M3 Max that
PERF.md's numbers come from, so it's a Mac card.

## Problem

T2438 landed the `code search 10k files` bench group in
`crates/fe-nav/benches/nav.rs` and the PERF.md § Code search numbers
(157.5 MB; 3 words 570 ms fastest). It set no budgets, because the numbers
were over its limits and tuning came first. Once cards 1 and 2 land, the
numbers are stale, and nothing catches a regression.

## Change

1. **Measure.** Run `cargo bench -p fe-nav --bench nav -- "code search"` on
   the Mac with other lanes quiet. Wait for a load average under about 10;
   a background wait on `sysctl -n vm.loadavg` works. Do at least two runs,
   and take each case's fastest sample of either run.
2. **PERF.md § Navigation, Code search** (the subsection T2438 added):
   - Replace the stats line (files, chunks, terms, postings,
     `approx_bytes`, peak RSS growth) and the four rows (median, with the
     fastest in brackets).
   - Fill the Limit column with the budgets.
   - Replace the "No budgets yet" sentence with the date and load.
   - Keep the comparison with the symbol index (2.08 s, 63.5 MB) and add
     one sentence on what cards 1 and 2 changed, from 157.5 MB and 570 ms.
3. **`perf-budgets.toml`**: four `[bench."code search 10k files/…"]`
   entries, for `build default threads`, `query 3 words`,
   `query rare identifier` and `query 8 words`. Each has
   `bench = "fe-nav/nav"`, `fastest_ms` at the measured fastest +20%
   (rounded as the file's others are), and its PERF.md `row`. Follow the
   layout of the `fe-project/finder` entries: one field per line, since
   `scripts/bench-budgets.sh` parses it line by line.
4. **`crates/fastedit/src/perf_budgets.rs`**: add an `fe-nav/nav` row with
   the four full case ids to `BENCH_CASES`. An unknown budget key is an
   error there.

**Stop rule:** don't tune in this card. If a 3-word query's fastest is
still over 20 ms, or `approx_bytes` is over 80 MB, record the numbers in
PERF.md, set no budgets, and block with them.

## Files

- `PERF.md`
- `perf-budgets.toml`
- `crates/fastedit/src/perf_budgets.rs`

## Precedent

T2438's spec (C2 and C3), and the `fe-project/finder` budgets in
`perf-budgets.toml`.

## Tests

- `scripts/bench-budgets.sh` passes against that run's `target/criterion`.
- fastedit tests
  `perf_budgets::tests::the_shipped_budgets_parse_and_budget_everything_perf_measures`
  and `perf_budgets::tests::every_bench_case_a_budget_can_name_is_one_its_bench_reports`
  pass.

## Implementation notes

- **Under load.** Another lane (T2440) kept the load average over 10. C1,
  as respecced, takes back-to-back runs under the usual lane load, with the
  load noted and the fastest samples used (review p4b338 F1).
  Three alternating rounds, 10:43 to 10:50 on 2026-12-14, load 10 to 19.
  The base binary had `crates/fe-nav/src` as of before T2482 (`a157c1024^`).
  `PERF.md` says so too.
- `scripts/bench-compare.sh base head` (fastest of 3 rounds): build 1.34 to
  1.35 s, 3 words 157.93 to 4.65 ms, 8 words 160.27 to 2.19 ms, rare
  identifier 164.10 ms to 229 µs. `scripts/bench-budgets.sh` on the three
  head rounds exits 0, all four cases within budget.
- The budgets come from loaded samples, so a quiet run has more room than
  20%, while a single loaded round can be over (3 words 7.33 ms against
  5.6 ms in one).
- **Reused:** the `code search` bench group, `scripts/bench-compare.sh`,
  `scripts/bench-budgets.sh` and `BENCH_CASES`; no new code or harness.
