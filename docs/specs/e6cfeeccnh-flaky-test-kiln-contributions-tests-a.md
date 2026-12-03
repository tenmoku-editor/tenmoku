---
task_uid: "01m8x4bkqs1bwe8we6cfeeccnh"
task: "T804"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo test -p kiln --lib contributions::tests passes"
    required: true
    manual: false
  - id: "C2"
    text: "50 consecutive runs of cargo test -p kiln --lib -- contributions::tests (default test threads, plain cargo test as scripts/check-framework-standalone.sh runs it) all pass"
    required: true
    manual: false
  - id: "C3"
    text: "Both locale tests take one module-level locale lock for their whole body, it resets the locale with kiln_l10n::set_locales(\u0026[]) on drop, and neither test's assertions change"
    required: true
    manual: false
---

# Flaky test: kiln contributions::tests::a_panel_toggle_is_titled_in_the_locale_set races a_locale_set_during_init_titles_the_menus on the process-wide qps-ploc locale under plain cargo test (Mac T2353)

Flaky test: `kiln contributions::tests::a_panel_toggle_is_titled_in_the_locale_set` (kiln/crates/kiln/src/contributions.rs) sees the fake `qps-ploc` label before it sets any locale.

Seen in GitHub CI run 46968528955 on main (d78968747), Linux job, the plain-`cargo test` kiln standalone step (target /tmp/kiln-standalone-target). Its first `assert_eq!(titles(cx), english())` failed with
left `(Some("Toggle Outline"), "⟦Töggléd Outline⟧", "Toggle Outline")`, right `(Some("Toggle Outline"), "Toggle Outline", "Toggle Outline")`.
The same step passed on the three main runs before it.

Cause: the string catalogue (`kiln_l10n`'s CURRENT, REQUESTED and GENERATION, and kiln-platform's `locale::APPLIED`) is one per process, and plain `cargo test` runs a binary's tests on threads. Two unit tests in contributions.rs's `tests` module switch it to `qps-ploc` and neither serialises: `a_panel_toggle_is_titled_in_the_locale_set` (sets qps-ploc, then en-US) and `a_locale_set_during_init_titles_the_menus` (its `LocaleAtInstall("qps-ploc")` source sets qps-ploc during `init` and never puts it back). When they overlap, the toggle's registry label (resolved from the process catalogue) is already fake while the menu item, built earlier, is English. The `FAKE_TOGGLE` comment "No other test here switches to it" is stale. nextest (a process per test) hides it.

Fix, test-only: in contributions.rs's `tests` module, add a locale lock as the kiln crate's other locale tests do (kiln/crates/kiln/tests/l10n_catalogue.rs `locale_guard`, kiln-platform's `test_lock::locale`, which is `pub(crate)` and so not reachable from kiln): a `static LOCALE: Mutex<()>` and a guard that takes it ignoring poison and calls `kiln_l10n::set_locales(&[])` on drop. Both tests take it first and hold it for their whole body. Fix the stale `FAKE_TOGGLE` comment to say both tests switch to it under the lock. Change no assertion and no non-test code.

No regression test (test-only fix): prove it with repeated runs of the kiln lib tests under plain `cargo test`, the way CI's standalone step runs them.

## Implementation notes

- Added `LOCALE`, `LocaleGuard` and `locale_guard` to contributions.rs's `tests` module; both locale tests hold it for their whole body. No assertion or non-test code changed.
- Reused pattern, not code: the same guard is at `kiln/crates/kiln/tests/l10n_catalogue.rs:130-150`, and an integration test and a unit test can't share it without a test-support export; kiln-platform's `test_lock::locale` is `pub(crate)`. A shared exported locale guard (for example in kiln-l10n behind a test feature) could replace these copies, outside this task's scope.
- `cargo test -p kiln --lib -- contributions::tests` (default test threads) passed 50 of 50 consecutive runs.
