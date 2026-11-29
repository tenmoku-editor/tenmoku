---
task_uid: "01m8jxt3rvydw8hc6mjyaa1xa0"
task: "T784"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "body_roundtrip::a_time_round_trips_through_system_time and watch_search_host::a_hosted_search_with_globs_matches_search_filtered expect what Windows gives: a Time in whole 100 ns that this machine's SystemTime holds (the full range stays on unix), and the hits' rels in the host's separator form; no product code changes"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test passes a_time_round_trips_through_system_time and a_hosted_search_with_globs_matches_search_filtered on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only"
    required: true
    manual: false
---

# Windows: remote-proto Time round-trip (100 ns SystemTime) and hosted-search rel separators in tests (Mac T2087)

# Windows: remote-proto Time round-trip (100 ns SystemTime) and hosted-search rel separators in tests (Mac T2087)

GH CI windows Test fails two tests that assume unix's `SystemTime` and path separator (pr15 run, 2026-11-29, run 46221908285):

- `fe-remote-proto::body_roundtrip a_time_round_trips_through_system_time` (crates/fe-remote-proto/tests/body_roundtrip.rs:460). The property draws any `nanos` in `0..1_000_000_000` and `secs` in `±2^40`, and expects `Time::from(time.to_system_time().unwrap()) == time`. Windows' `SystemTime` counts 100 ns intervals, so a `nanos` that isn't a whole 100 ns comes back rounded down. Fix (test only): off unix, draw `nanos` in whole 100 ns (`(0u32..10_000_000).prop_map(|n| n * 100)`). Also keep `secs` within what this machine's `SystemTime` holds, or treat `to_system_time() == None` ("where this machine can't hold it", crates/fe-remote-proto/src/fs.rs:215) as a pass rather than unwrapping it. Windows' `SystemTime` is an i64 of 100 ns intervals from 1601, about ±9.2e11 s, which is less than 2^40 ≈ 1.1e12 s. Keep the full range on unix.
- `fe-project::watch_search_host a_hosted_search_with_globs_matches_search_filtered` (crates/fe-project/tests/watch_search_host.rs:88). It asserts the hits' `rel`s are `["docs/e.md", "src/b.rs"]`, but search builds `rel` as `rel.to_string_lossy()` of a relative `PathBuf` (crates/fe-project/src/search.rs:822), which is `docs\e.md` on Windows. Fix (test only): compare the rels in the host's form, for example expected rels built with `Path::new("docs").join("e.md")`, or both sides with `\` replaced by `/`. The `got == expected` comparison, hosted search against direct search, is unchanged.

Test-only: no product code changes; macOS and Linux runs unchanged.

## Tests

- `a_time_round_trips_through_system_time` and `a_hosted_search_with_globs_matches_search_filtered` pass on GH CI windows Test, run on a ci/T<n>-windows draft PR (manual), and pass on the gate.
- Criteria-file names: `a_time_round_trips_through_system_time` and `a_hosted_search_with_globs_matches_search_filtered` (bare, unique; or `fe-remote-proto::body_roundtrip.<name>` and `fe-project::watch_search_host.<name>`).

## Helium reconstruction (lead, 11-29)

The Mac brief shows only the title, the scope and C1's start ("body_roundtrip::a_time_round_trips_through_system_time and watch_search_host::a_hosted_search_with_globs_matches_…"). Helium wrote C1's tail, C2, C3 (in the pattern of the other six cards) and this whole spec. Checked at helium main 80ceac79c: both tests assert what the title says Windows breaks. **Two things for the lead:** (1) The `secs` range is helium's addition, from std's Windows `SystemTime` (i64 100 ns intervals). proptest shrinks to `nanos = 1`, so a CI log would show only the 100 ns failure, and the range would fail next. (2) `fe_host::FileMatches::rel` is documented as "`/`-separated" (crates/fe-host/src/search.rs:69), but search.rs:822 gives `\` on Windows. A test-only fix accepts the code over its doc. Fixing search to give `/` would be a product change, outside this card.

## Implementation notes

- `a_time_round_trips_through_system_time` draws from `system_time()` in
  body_roundtrip.rs. On unix it is the old ±2^40 s with any nanosecond; off
  unix it is whole 100 ns from 1601 to the last whole second an `i64` of
  100 ns holds. std 1.98.1's Windows `SystemTime` refuses times before 1601,
  so the lower bound is -11644473600 s. The `unwrap` stays, so a `None` in
  range still fails. The `time()` strategy for wire round-trips is unchanged.
- The hosted-search test writes the expected rels with
  `MAIN_SEPARATOR_STR`, as finder_dir_replaced_by_file.rs does.
- Carried finding T724 F3 (same file): the watch wait now ends when every
  changed path has been delivered, or a `Rescan`, not when `last.rs` is
  named. `Wait::missing` is shared by the wait and `compare`. One synthetic
  test covers a late path and a rescan after `last.rs`. This makes the watch
  test more lenient on all platforms (it accepts a rescan); the real
  filesystem comparison stays. Known limit: a path dropped with no rescan
  still fails at the deadline.
- Reused the files' existing `batch`, `changes_through` and `Wait`; added a
  `paths` helper beside `batch`.
- Checked on helium: all 35 tests of the two binaries pass on Linux, and
  `cargo clippy --target x86_64-pc-windows-msvc -- -D warnings` is clean for
  both (check only: nothing links or runs there). No product code changed.
