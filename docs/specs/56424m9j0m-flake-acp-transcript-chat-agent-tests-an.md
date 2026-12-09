---
task_uid: "01m9dj8930wf8ffm56424m9j0m"
task: "T2463"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "an_empty_replay_replaces_the_saved_transcript_and_its_title_applies holds the fake's session/load answer until after its saved-transcript assert, reusing the existing gate pattern; no production code changes"
    required: true
    manual: false
  - id: "C2"
    text: "The test passes 50 consecutive runs under load, with the count recorded in Implementation notes"
    required: true
    manual: false
---

# Flake: acp_transcript::chat_agent_tests::an_empty_replay_replaces_the_saved_transcript_and_its_title_applies sees the empty session/load replay before its saved-transcript assert (GH CI 0350a2f47)

GitHub CI's `check` job failed on main 0350a2f47 (run 48281116949) on one test, fe-workbench `acp_transcript::chat_agent_tests::an_empty_replay_replaces_the_saved_transcript_and_its_title_applies`, at crates/fe-workbench/src/chat_agent_tests.rs:1128: `left: []`, `right: ["Hello."]`. It passed on the three main runs before (c91de9220, a02ba965a, a99fc8997), so it is intermittent.

Cause (test-side race): the first assert, `assert_eq!(texts(..), ["Hello."])`, runs after `reopen()`. `reopen()` calls `draw()`, which settles the app while real time passes for the fake ACP adapter. When the fake's empty `session/load` replay lands inside that settle, it has already replaced the saved transcript before the test looks. The production behaviour is what the test's second half requires; the test's first look is unsynchronised.

Do: make the first look deterministic. Hold the fake's `session/load` answer behind a gate file until after the saved-transcript assert, the way `ended_after_a_failed_reload_and_a_revert` already does with its `gate`, then release it and assert the replacement and the title. Reuse that test's gate helper rather than writing a second one. Test-only change: no production code.

This is a test-only flake fix, so it has no regression test. Prove it with repeated runs under load: run the test at least 50 times while a build runs, e.g. `cargo nextest run -p fe-workbench --run-ignored all -E 'test(an_empty_replay_replaces_the_saved_transcript_and_its_title_applies)' --stress-count 50` or a shell loop, and record the count in Implementation notes.

## Implementation notes

- The test now sets `load_gate` (same file-gate pattern as `ended_after_a_failed_reload_and_a_revert`, chat_agent_tests.rs) so the fake holds its session/load answer; it writes the gate after the saved-transcript assert. No production change; there was no gate helper to share, the pattern is a script key plus `std::fs::write`.
- Stress: 50/50 passes idle and 50/50 with 8 CPU-burn loops running (`cargo nextest ... --stress-count 50`).
