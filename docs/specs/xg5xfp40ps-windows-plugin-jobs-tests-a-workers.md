---
task_uid: "01m8jxt0ce4phjthxg5xfp40ps"
task: "T779"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "load_stream and the test canonicalize root and outside in the user-facing form (dunce or kiln_core::path_util::canonicalize), not std's fs::canonicalize, which gives the verbatim \\\\?\\ form on Windows"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test passes plugin_host::plugin_jobs::plugin_jobs_tests::a_workers_programs_start_in_its_roots_only on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only"
    required: true
    manual: false
---

# Windows: plugin_jobs_tests a_workers_programs_start_in_its_roots_only sets a verbatim \\?\ root (std canonicalize), which has no guest path, so the open root's job is refused (Mac T2230)

# Windows: plugin_jobs_tests a_workers_programs_start_in_its_roots_only sets a verbatim \\?\ root (std canonicalize), which has no guest path, so the open root's job is refused (Mac T2230)

`fe-workbench plugin_host::plugin_jobs::plugin_jobs_tests::a_workers_programs_start_in_its_roots_only` fails on GH CI windows Test (pr15 run, 2026-11-29, run 46221908285): the `in` job in the open root ends Failed, not Passed.

Cause (test side): `load_stream` (:1203) sets the jobs' roots to `root.canonicalize()`, which on Windows is the verbatim `\\?\C:\…` form. kiln-plugin maps roots to guest paths with `paths::root_to_guest`, and it gives a root still in `\\?\` form no guest path (`Unmapped::LongRoot`, kiln/crates/kiln-plugin/src/paths.rs:90). That covers both checks a job's folder goes through: `jobs::is_open_root` (kiln/crates/kiln-plugin/src/jobs.rs:859) and `Streams::cwd` → `paths::to_host_within` (kiln/crates/kiln-plugin/src/process_stream.rs:246, paths.rs:121). `guest(&root)` still maps, because `to_guest` strips the prefix, but it lies in no root, so the start is denied. The product is right: the app's roots come in user-facing form (dunce, as Cargo.toml's `dunce` entry explains).

Fix (test only, crates/fe-workbench/src/plugin_jobs_tests.rs): canonicalize `root` in `load_stream`, and `outside` in the test (:1281), in the user-facing form with `dunce::canonicalize`, a dependency of fe-workbench that its other tests already use (open_at_tests.rs, layout_tests.rs, plugin_dev_tests.rs). That form also expands a runner TEMP given as an 8.3 short name. `outside` maps either way. Change it too, so that both paths take the form the app uses. Nothing else changes.

## Tests

- `plugin_host::plugin_jobs::plugin_jobs_tests::a_workers_programs_start_in_its_roots_only` passes on GH CI windows Test, run on a ci/T<n>-windows draft PR (manual), and still passes on the gate.
- Criteria-file name: `plugin_host::plugin_jobs::plugin_jobs_tests::a_workers_programs_start_in_its_roots_only` (written bare).

## Helium reconstruction (lead, 11-29)

The visible words are the Mac's. Helium completed the end of the title, C1's tail, the C2 tail, the run date, the rest of the Cause after "the verba…", the rest of the Fix after "and `outside` in…", and the Tests section. Checked at helium main 80ceac79c: the verbatim root has no guest path, as the cause says. **C1 names `kiln_core::path_util::canonicalize`, which exists neither at helium main nor at mac/main 9adb2b8a0.** There's no `path_util` module anywhere under kiln/. The card's fix uses `dunce::canonicalize`, which C1 also allows.

## Implementation notes

- Reused the workspace's `dunce` dependency (`dunce::canonicalize`), as other fe-workbench tests do. C1's other option, `kiln_core::path_util::canonicalize`, doesn't exist here.
- Both calls in `plugin_jobs_tests.rs` changed (`load_stream`'s `root`, the test's `outside`); no product code.
- On Linux the test passes with the change.
- C2: draft PR #17 (`ci/t2230-windows`, 7e600a8f5), windows Test, [run 46286012078 job 141418697140](https://github.com/tenmoku-editor/tenmoku/actions/runs/46286012078/job/141418697140): `PASS [   0.821s] fe-workbench plugin_host::plugin_jobs::plugin_jobs_tests::a_workers_programs_start_in_its_roots_only`. Its `plugin_jobs_tests.rs` is the same blob (636d071c1) as this branch's; its base is mac/main effd6635e + 5709659ce (Windows Clippy fix).
- The windows job as a whole failed. Per the lead, its other 15 failures are shared by all of draft PRs #16-#20, and this test fails on the four without the fix.
