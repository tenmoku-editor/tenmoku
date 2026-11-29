---
task_uid: "01m8jxszqbf0tvm9tg5zkvztmb"
task: "T778"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test's rename-over swap changes the file's length, with a comment that off unix a stamp has no file identity; nothing else in the test changes"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test passes agent_tools::tests::only_the_file_the_walk_opened_is_reached on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only"
    required: true
    manual: false
---

# Windows: agent_tools only_the_file_the_walk_opened_is_reached swaps in same-length text, which a len+mtime DiskStamp can't tell from the old file (Mac T2229)

# Windows: agent_tools only_the_file_the_walk_opened_is_reached swaps in same-length text, which a len+mtime DiskStamp can't tell from the old file (Mac T2229)

`fe-workbench agent_tools::tests::only_the_file_the_walk_opened_is_reached` fails on GH CI windows Test (pr15 run, 2026-11-29, run 46221908285).

Cause: the swap writes "two\n" over "one\n", the same length, and on Windows `fe_host::DiskStamp` (crates/fe-host/src/lib.rs:59) is len+mtime only: its `dev` and `ino` are `#[cfg(unix)]`. Off unix, `agent_tools::same_file` (crates/fe-workbench/src/agent_tools.rs:1373) compares the whole stamp. `swap.txt` is written and renamed over `a.txt` within one tick of the file clock, so it has the same mtime too. The stale stamp `before` still matches, `vet(dir, "a.txt", &[(path, before)])` is Ok, and the `is_err()` assertion fails. On unix the swap is caught by its new inode, which is the case the test is about.

Fix (test only, crates/fe-workbench/src/agent_tools_tests.rs): make the swapped-in text a different length (for example "three\n"), and expect that text in the later `loaded.text()` assertion. Add a comment at the swap saying that off unix a stamp has no file identity (len+mtime only), so the swapped file must differ in length. Leave agent_tools.rs, fe-host and the rest of the test alone.

## Tests

- `agent_tools::tests::only_the_file_the_walk_opened_is_reached` passes on GH CI windows Test, run on a ci/T<n>-windows draft PR (manual), and still passes on the gate (macOS and Linux).
- Criteria-file name: `agent_tools::tests::only_the_file_the_walk_opened_is_reached` (a lib unit test, written bare).

## Helium reconstruction (lead, 11-29)

The Mac brief cut this card off at "…". The visible words are the Mac's. Helium completed the end of the title, the end of C1 ("nothing else in the test changes"), the C2 tail, the run date, the rest of the Cause after "crates/fe-host/src…", the Fix after "(for examp…", and the Tests section. Checked at helium main 80ceac79c: DiskStamp's identity fields are `#[cfg(unix)]`, and `same_file` compares whole stamps off unix, as the cause says.

## Implementation notes

- The swapped-in text is now "three\n" (6 bytes, against "one\n"'s 4), with the comment at the swap; the later `loaded.text()` assertion expects it. No production code changed.
- Reused the test's existing helpers (`folder`, `vet`, `stamp`, `same_file`); nothing new.
- Checked on Linux: the test passes.
- Windows (C2), run by the lead: PR #16, GH CI windows Test, https://github.com/tenmoku-editor/tenmoku/actions/runs/46286011737/job/141418696017: `PASS [   0.065s] fe-workbench agent_tools::tests::only_the_file_the_walk_opened_is_reached`. Its tree was mac/main effd6635e + 5709659ce + this card's test diff (local branch `ci/t2229-windows`, 3ff0d2092); its `agent_tools.rs` and `agent_tools_tests.rs` are the same as this lane's.
- macOS (C3, review ph6gaz F1): the same run's `check` job (macos-15, `cargo nextest run --workspace`), https://github.com/tenmoku-editor/tenmoku/actions/runs/46286011737/job/141418696266, concluded success: `PASS [   0.029s] ( 7075/12615) fe-workbench agent_tools::tests::only_the_file_the_walk_opened_is_reached`, `12615 tests run: 12615 passed, 68 skipped`. Same tree as the Windows job.
- That run's other Windows failures are the 15 shared by the lent-chore PRs #16-#20, none in this test.
- Limit of the evidence: without the fix the test also passed on PRs #17, #19 and #20 and failed only on #18 (it depends on both writes sharing an mtime), so one pass is consistent with the fix, not proof of it. The cause above is what carries it.
