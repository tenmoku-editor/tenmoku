---
task_uid: "01m8g64b4wpm39n5f5ar1chj0k"
task: "T2192"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "the check job's Free runner disk step removes the unselected Xcode_*.app bundles, unused hostedtoolcache entries and ~/.dotnet, printing df -h / before and after"
    required: true
    manual: false
  - id: "C2"
    text: "the check job frees the workspace's test binaries between Test and Screenshots, as the linux job does"
    required: true
    manual: false
  - id: "C3"
    text: "a GitHub Actions run of the check job on the branch passes Test and Screenshots; its URL is in Implementation notes"
    required: true
    manual: false
---

# GitHub CI check job: free more runner disk (unused Xcode bundles, toolcache, .dotnet) and drop test binaries before the screenshots step, so Test and Screenshots stop failing with errno=28

GitHub CI's `check` job (runs-on macos-15) fails Test on every main push since 8db3bc675 (T2181, merman): the runner disk fills (`ld: write() failed, errno=28` linking fe-vim's ~173 test binaries). Before that the same full disk failed the later "Screenshots match their goldens" step (No space left on device) since at least 9ffb2efa5 (11-24). The existing "Free runner disk" step (T1756) only takes free space from ~44 Gi to ~61 Gi.

Fix in .github/workflows/ci.yml only:
- check job's "Free runner disk" step: also remove the Xcode_*.app bundles other than the selected one (`xcode-select -p`), and unused /Users/runner/hostedtoolcache entries and ~/.dotnet; keep `df -h /` before and after.
- copy the linux job's "Free the workspace's test binaries" step into the check job, between Test and "Screenshots match their goldens".

Proof is a green `check` job on a branch push or workflow_dispatch run (`gh run`), with df output showing the margin; note the run URL in Implementation notes. Don't change the test or screenshot commands. The lasting fix (fe-vim tests into one binary, as T1234 did) is a separate card.

## Implementation notes

- C3: green `check` job on commit b16050810, merged by GitHub into main at
  98756b7e1 (draft PR #13, branch `ci/t2192-macos`, evidence only):
  https://github.com/tenmoku-editor/tenmoku/actions/runs/46189801386/job/141117771584
  Test: 12335 passed, 65 skipped. Screenshots passed. The `windows` job in
  that run failed at Clippy; `linux` and `deny` passed.
- `df -h /` available in that job:

  | point | available |
  | --- | --- |
  | before Free runner disk | 44 Gi |
  | after Free runner disk (the old step reached 61 Gi) | 109 Gi |
  | after Test | 41 Gi |
  | after freeing test binaries (`target/debug/deps` 62G to 9.1G) | 93 Gi |

- Free runner disk took 6m09s with the Xcode bundles deleted in parallel
  (about 4 minutes of it that deletion). The serial version, run 46177861955,
  took about 10 minutes (about 9 on the bundles).
- `fe-workbench tests::lsp::a_missing_python_server_says_how_to_install_it`
  timed out after 60 s in run 46177861955 (commit 220fa23e6, the only failure
  of 12335) and passed in 0.6 s in the run above. The cause is unknown; it
  looks intermittent.
- Reuse: "Free the workspace's test binaries" is the linux job's script, copied
  as the spec asks. The copies are `.github/workflows/ci.yml:60` (check) and
  `.github/workflows/ci.yml:126` (linux); a shared script could replace both,
  outside this card's scope.
