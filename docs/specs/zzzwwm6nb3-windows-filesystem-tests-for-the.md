---
task_uid: "01m7w5hpc4f1ce1vzzzwwm6nb3"
task: "T2034"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "On Windows CI, a package whose link chain passes through an intermediate absolute symlink to a missing file in the live package dir is not grantable, and a standalone absolute link elsewhere with a missing end stays grantable, for drive-letter and \\\\?\\ verbatim paths, using real symlinks (skipped with a note when symlinks can't be created)"
    required: true
    manual: false
  - id: "C2"
    text: "The tests live in crates/fe-workbench/src/lsp_consent_snapshot_windows_tests.rs under cfg(windows); the Windows job of a draft PR run shows them PASS; existing lsp_consent* tests still pass on macOS"
    required: true
    manual: false
---

# Windows filesystem tests for the extension package symlink resolver: real intermediate absolute links and dangling ends (review follow-up of T2024 F11)

Review follow-up of T2024 F11 (codex review 7c58qh, candidate 7qcwc3, medium, marked follow-up). Windows backlog: evidence comes from GitHub Windows CI on a draft PR (the PR is tested merged with main).

T2024's symlink resolver (crates/fe-workbench/src/lsp_consent_snapshot.rs, around line 824) keeps Windows drive and UNC prefixes through absolute hops (review F8). Its inline windows_tests check this only on synthetic paths. They never create an intermediate symlink on a real Windows filesystem, and never run the live-package and staged-copy checks there.

Add Windows filesystem tests in a new file, crates/fe-workbench/src/lsp_consent_snapshot_windows_tests.rs, declared cfg(windows) from lsp_consent_snapshot.rs. Make real symlinks under a temp dir; skip with a printed note when the process can't create symlinks, which needs Developer Mode or the privilege. Cover two cases. First, a package link whose chain goes through an intermediate absolute link and ends at a missing file inside the live package dir: assert the package is not grantable. Second, a standalone absolute link elsewhere with a missing end: assert it stays grantable. Cover both drive-letter paths and a \\?\ verbatim path. Test only: no production change unless a test shows a real bug.

## Implementation notes

- Tests: `lsp_consent_snapshot_windows_tests.rs`, module `lsp_consent::lsp_consent_snapshot::windows_fs_tests`:
  `a_chain_through_an_absolute_link_to_a_missing_live_file_is_not_grantable` and
  `an_absolute_link_elsewhere_with_a_missing_end_stays_grantable`. Each case runs `check_live_links`, the staged copy
  (`copy_tree`, `check_links`) and the consent grant.
- Targets are written by drive letter, as a short `\\?\` path (`read_link` drops its prefix) and as a `\\?\` path past
  260 characters (it keeps it; the test asserts that). The intermediate link is tried as a file link and a folder link.
- **Production change, from reading std rather than from a run:** `read_link` keeps `\\?\` on a target past 260
  characters, and `Path::starts_with` doesn't match it with the drive-letter live directory, so such a dangling target
  into the live package was grantable. `within` in `lsp_consent_snapshot.rs` compares the two spellings as equal.
  05b08a086 has the tests without the fix; the chain test is expected to fail there on Windows (long name, file hop),
  and 7889842d4 fixes it. Not yet seen on Windows.
- Checked on macOS: clippy `-D warnings` for fe-workbench tests, native and `x86_64-pc-windows-msvc` (C compiler, `ar`
  and `llvm-rc` stubbed, so a type check only); the 71 `lsp_consent*` and l10n tests pass.
- Reused `dunce`, `tempfile` and the production `check_live_links`, `copy_tree` and `check_links`.
- Copies to share (outside this scope): ERROR_PRIVILEGE_NOT_HELD is `privilege_not_held` in `plugin_dev.rs:148`
  (private); the server fixture and grant steps resemble `lsp_consent_snapshot_tests.rs:44` and `:76`, a Unix-only file.
  `strip_verbatim` (`vim_host.rs:877`, `fe-project/src/win.rs:430`) rewrites a path rather than comparing two.
- Follow-up, not fixed or tested: the same comparisons are case-sensitive and a missing end isn't canonicalized, so a
  dangling target spelling the live directory in another case (Windows, and case-insensitive APFS) or by 8.3 short names
  looks grantable from the code.
