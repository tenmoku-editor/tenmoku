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
