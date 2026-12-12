---
task_uid: "01m9nmtvs61d4rb78st38wjkk2"
task: "T2492"
rev: 2
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1682

Findings of the review of T1682 that don't block the merge (below merge.block_severity):

- F10 medium tools/e2e-macos/TenmokuE2E/Support.swift:120: The rebase changed log_file.rs to write to TENMOKU_STATE_DIR/tenmoku.log, but teardown still searches HOME/Library/Logs/Tenmoku/tenmoku.log. Consequently, app logs are silently omitted from XCTest attachments, contrary to Build requirement 2. Confirmed in the final November 28 run: 36 state-directory logs exist, but the attachment manifest contains zero tenmoku-log entries.
  fix: Attach state/tenmoku.log and update the stale path comments. Verify that launched tests export their logs, and detect missing expected logs so this cannot silently regress.
  instances: tools/e2e-macos/TenmokuE2E/Support.swift:120

## Implementation notes

- F10: the teardown now attaches `state/tenmoku.log`. A test that launched the app and left
  no log fails, after the app is terminated. `scripts/e2e-macos.sh` also fails a run that has
  a `launched-<test>-<iteration>-<n>` record with no `tenmoku-log-<test>-<iteration>.txt`,
  so a teardown that stops attaching the log can't pass.
- Reused the existing attachment naming, the launch-record audit and the `fake-launch`
  stand-in (extended with `MODE=no-log`).
- Checked: `fake-launch` reports 0 of 2 records without a log, and 2 of 2 with
  `MODE=no-log`; `shellcheck` is clean; `xcodebuild build-for-testing` succeeds.
- Not run: the UI suite itself, which takes over the desktop's keyboard and mouse. So the
  export of a real launched test's log is still to be seen in the next
  `scripts/e2e-macos.sh` run, whose "app logs" line should report 0 missing.
