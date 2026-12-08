---
task_uid: "01m9a9btez9fd8b29b9nhts6ny"
task: "T867"
rev: 3
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh, scripts/bundle-macos.sh and scripts/draft-release-notes.sh each reject a version whose base is not exactly three numeric components without leading zeros: 1-preview.2, 0.3-preview.2, 0.3.0.4-preview.2 and 00.3.0-preview.2 fail with a message naming the X.Y.Z-preview.N form, and 0.4.0-preview.4, 0.4.0 and 10.0.1-preview.12 still pass"
    required: true
    manual: false
  - id: "C2"
    text: "The base check lives once in a new scripts/release-version.sh that the three scripts source, and the three script tests gain regression cases for those four malformed bases. On helium, scripts/test-check-release-version.sh and scripts/test-draft-release-notes.sh pass. scripts/test-bundle-macos.sh and scripts/test-release-workflow.sh need macOS (codesign, ditto, PlistBuddy, cc -arch arm64): on helium both pass bash -n, test-release-workflow.sh copies release-version.sh beside check-release-version.sh, and its checks before the C4 block pass (manual evidence). The Mac runs both scripts in full when the batch returns."
    required: true
    manual: false
---

# Follow-ups from review of T1996 (Mac T2365)

Findings of the review of T1996 that don't block the merge (below merge.block_severity):

- F1 medium scripts/check-release-version.sh:23: The three version validators check allowed characters but never require exactly three base components or reject leading zeros. Consequently, malformed versions such as 1-preview.2, 0.3-preview.2, 0.3.0.4-preview.2 and 00.3.0-preview.2 pass validation. The new bundle and notes options can therefore produce artifacts for versions outside the documented X.Y.Z-preview.N contract; the tests miss this class.
  fix: Validate the base as exactly three numeric components without leading zeros, consistently across all three scripts, and add regression cases for malformed bases.
  instances: scripts/check-release-version.sh:23, scripts/bundle-macos.sh:158, scripts/draft-release-notes.sh:66

## Implementation notes

- `is_version` moved from check-release-version.sh into scripts/release-version.sh, which the three
  scripts source. `check-release-version.sh --notes` now validates its version too.
- Passed on Linux: test-check-release-version.sh, test-draft-release-notes.sh, `sh -n`/`bash -n` on
  release-version.sh, bundle-macos.sh and test-bundle-macos.sh. bundle-macos.sh, run with a fake
  `uname` printing Darwin and `--binary /nonexistent`, refused the four malformed bases with the
  X.Y.Z-preview.N message and let 0.4.0-preview.4, 0.4.0 and 10.0.1-preview.12 through to the
  binary check.
- Not run, left for the Mac: `scripts/test-bundle-macos.sh` (all of it, including the new cases
  after the preview-versions check).
- scripts/test-release-workflow.sh now copies release-version.sh into its temp layout, and its
  "wrong tag" case uses v1.2.4: v1.2.3.1 is now refused as malformed, before the version mismatch.
- That test does not pass on Linux and could not before this task: it runs bundle-macos.sh,
  codesign, ditto and PlistBuddy (from "# C4: with no secrets"), and later `cc -arch arm64`. With
  actionlint 1.7.12 (`mise exec actionlint@1.7.12 --`) every check before the C4 block passes,
  the check-release-version.sh ones included. The Mac has to run the whole test.
