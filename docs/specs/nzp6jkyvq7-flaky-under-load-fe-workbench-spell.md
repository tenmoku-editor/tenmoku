---
task_uid: "01m8m3v5n7dctbxqnzp6jkyvq7"
task: "T2238"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-workbench -E 'test(spell_ranges_tests)' passes"
    required: true
    manual: false
  - id: "C2"
    text: "200 runs of spell_ranges_tests::completeness_covers_what_was_asked_past_the_rows under load (another cargo build or nextest run going) give 0 failures; the counts and load average are recorded in the close-out"
    required: true
    manual: false
  - id: "C3"
    text: "The test still asserts that row 1 alone is complete and that a range past it is not (the missing rustdoc language)"
    required: true
    manual: false
---

# Flaky under load: fe-workbench spell_ranges_tests::completeness_covers_what_was_asked_past_the_rows (checked_highlights(row).complete false)

Flaky under load: `fe-workbench spell_ranges_tests::completeness_covers_what_was_asked_past_the_rows` (crates/fe-workbench/src/spell_ranges_tests.rs:675) fails `assertion failed: syntax.checked_highlights(row).complete`.

Seen 11-29 ~16:55Z in the stack 281 recheck (`cargo nextest run -p fe-workbench -p fe-keymap`, load average 50-60): 4315 passed, this one failed. Then 1 failure in 5 runs alone at load ~45. The stack touched nothing in fe-syntax or spell checking (it changed the shortcuts model and a remote_no_ai test).

Likely cause: `Syntax::checked_highlights` runs its query under a time budget (fe-syntax, the 2 ms DEADLINE_AFTER budget) and reports `complete: false` when the budget runs out; under load, row 1 alone doesn't finish inside it. Find out which, and make the test deterministic without weakening what it checks: row 1 alone is complete, a range past it is not, because of the missing rustdoc language. Prefer a test-side fix, for example a budget the test controls or a retry until the parse settles. If the fix has to change production code (fe-syntax's budget handling), stop and ask the lead for a respec instead; that would also need a regression test.

Prove it with repeated runs under load: 200 runs of the single test while `cargo build` or another nextest run loads the machine, with zero failures, and record the counts in the close-out. Ask the lead before any cargo build.

## Implementation notes

**Cause** (from the code and the Cargo manifests; not reproduced here): fe-syntax
lifts the query budget only for its own tests and under `no-query-budget`.
fe-workbench doesn't ask for that feature, so `-p fe-workbench` highlights under
the real `QUERY_BUDGET` (2 ms, doubling to 16 ms). `DEADLINE_AFTER` is only
fe-syntax's own test hook. A build that includes fe-gpui's or fe-markdown's
dev-dependencies turns the feature on.

**Fix**, in the test file only: `settled` asks until highlighting had the time to
answer, parsing anew after four asks, since a range cut short at the cap stays
cached incomplete. It gives up after 60 s. The wider query is accepted only once
it has asked for the missing `rustdoc`, so a time-out can't pass for the
missing language, and row 1 alone is asserted not to ask for it. The file's
`found` helper wasn't reused: it compiles the missing languages, which this test
must control.

**C2**: C1's test binary (built at 5a2befc34), the one test run 200 times with
`--exact`, each in its own process, 11-30 01:06:38Z to 01:07:12Z: 200 passed,
0 failed. Load average (1 min) 68.3 min, 85.6 mean, 97.6 max. All 200 runs began
with another lane's cargo or rustc process running (a
`cargo nextest run ... -p fe-workbench` was seen just before). Slowest test
0.14 s. The old test wasn't run under the same load for comparison.

**Possible follow-up** (out of scope): `no-query-budget` on fe-workbench's
fe-syntax dev-dependency would cover its other highlighting tests too. For
example `found` (spell_ranges_tests.rs:45) retries on one `Syntax`, so a range
cut short at the cap stays incomplete through all its tries.
