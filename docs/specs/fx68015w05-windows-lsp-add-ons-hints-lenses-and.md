---
task_uid: "01m8jxt2dcxr7bhhfx68015w05"
task: "T782"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "When the until in lsp_add_ons.rs times out, its panic names which servers' hints, lenses or actions arrived"
    required: true
    manual: false
  - id: "C2"
    text: "Implementation notes give the Windows cause found by a repro, and the fix is in the test or its fake server; a product bug it finds is blocked for a card of its own, not fixed here"
    required: true
    manual: false
  - id: "C3"
    text: "GH CI windows Test passes tests::lsp_add_ons::hints_lenses_and_actions_come_from_both_servers on a ci/T\u003cn\u003e-windows draft PR (manual)"
    required: true
    manual: false
  - id: "C4"
    text: "macOS and Linux runs unchanged"
    required: true
    manual: false
---

# Windows: lsp_add_ons hints_lenses_and_actions_come_from_both_servers times out waiting for both servers' hints (cause to be found by a repro) (Mac T2233)

# Windows: lsp_add_ons hints_lenses_and_actions_come_from_both_servers times out waiting for both servers' hints (cause to be found by a repro) (Mac T2233)

`fe-workbench tests::lsp_add_ons::hints_lenses_and_actions_come_from_both_servers` (crates/fe-workbench/src/tests/lsp_add_ons.rs:366) fails on GH CI windows Test (pr15 run, 2026-11-29, run 46221908285). `AddOns::until` panics with "timed out waiting for both servers' hints" after its 60 s deadline. Linux and macOS pass it.

Work: reproduce on Windows (`scripts/ci-env.sh cargo nextest run -p fe-workbench -E 'test(=tests::lsp_add_ons::hints_lenses_and_actions_come_from_both_servers)'` on the Windows box), and find why fewer than two hints arrive.

1. Make the timeout say what arrived. When `until` times out in this test, the panic names which servers' hints, lenses or actions arrived: for each of the primary and the add-on, what it was asked (`AddOns::asked(fake, HINT)` and so on) and what the editor shows (`hints`, `lenses`). `until` is also used by tests/lsp_rename_add_ons.rs, which is outside this card's scope, so keep its signature. Add a variant, or pass a description that is built when the wait fails.
2. Find the cause with that output and a repro, and write it in `## Implementation notes`. Start with what differs on Windows between the two fakes. Both get `didOpen` (`open_style` waits for that), so look at whether each gets an inlay-hint request, whether its reply lands, and how the merge keys the two servers' hints.
3. Fix it in the test or its fake server. If the cause is a product bug, block (`rgt task block --note "<cause>"`) so that it gets a card of its own, rather than fixing product code here. The fake server is `fe_lsp::fake` (crates/fe-lsp/src/tests/fake.rs), outside this card's scope, so a fix there needs `rgt task respec --scope` first.

## Tests

- `tests::lsp_add_ons::hints_lenses_and_actions_come_from_both_servers` passes on GH CI windows Test, run on a ci/T<n>-windows draft PR (manual). The lsp_add_ons and lsp_rename_add_ons tests still pass on the gate.
- Criteria-file name: `tests::lsp_add_ons::hints_lenses_and_actions_come_from_both_servers` (written bare).

## Helium reconstruction (lead, 11-29)

The visible words are the Mac's, and C1 and C4 were not cut. Helium completed the end of the title after "(…", C2's tail after "a pr…", C3's tail, the line and date of the failure, the nextest filter's tail, and steps 1-3 after the repro command. The brief names no cause, so there's nothing to check against the code yet. **Helium additions:** `until` is shared with tests/lsp_rename_add_ons.rs, and the fake server's file is not in the Mac's scope.

## Implementation notes

### Cause

A timing race in the test, not a difference between the two fakes.

- `open_style` waited, in real time, until both fakes had the `didOpen`, and
  didn't draw afterwards. A server whose opening turned active after the last
  draw in `open` was still unseen by the workbench's hint slot.
- `wait(300 ms)` moves the executor's clock first, then draws. The move fires
  the hint request the slot already had pending (asked with one server seen;
  the manager sends it to both, which are placed). The draw then sees the second
  opening, and `sync_inlay_hints` puts a new request in place of the one in
  flight, behind a new 250 ms wait on the executor's clock
  (`lsp_inlay_hints.rs`, `REST`). The old request's answer is dropped.
- `until` moves only the manager's clock, so that wait never ends. A poll
  doesn't replace it either: the slot counts as busy.
- If `open`'s draws saw neither opening, nothing is pending when `wait` moves
  the clock: the draw after it starts the first wait, which likewise never ends,
  and no hint request is sent.
- `hint_changed_by_add_on_index_shows_at_next_poll` has the same `open_style`,
  `wait`, `until` sequence, so it can hang the same way (it did on Windows,
  below).

The product does what its module doc says (a server joining asks again), and in
the app the 250 ms timer fires by itself, so there's no product bug.

### Repro

Forced on Linux with a temporary `sleep(1500 ms)` before the add-on's launch in
`Launchers::launch`, which puts its opening after `open`'s draws. Without the
fix the test fails as on Windows, and the new report reads:

    timed out waiting for both servers' hints
    vscode-css-language-server: textDocument/inlayHint asked 1, answered 1; ...
    css-vars: textDocument/inlayHint asked 1, answered 1; ...
    shown: hints [], lenses [(0, ["primary lens", "add-on lens"])]

Temporary logging in `lsp_inlay_hints.rs` showed: slot sees 1 server, request
sent, slot sees 2 servers, nothing landed. With the fix and the same delay, all
`lsp_add_ons` and `lsp_rename_add_ons` tests pass.

### Repro under load, with no delay (Linux)

The tests with the report and without the fix (commit `5b625db97`'s
`tests/lsp_add_ons.rs`), nothing injected, on a 24-core machine at load about
40:

    cargo nextest run -p fe-workbench -E 'test(/^tests::lsp_(rename_)?add_ons::/)' \
        --stress-count 150 --no-fail-fast

147 iterations passed and 3 failed (35, 91, 122). Each failure was
`hints_lenses_and_actions_come_from_both_servers` alone, "timed out waiting for
both servers' hints", showing `hints []` and both lenses:

- two with `textDocument/inlayHint asked 0, answered 0` on both servers
  (neither opening seen before `wait`);
- one with `asked 1, answered 1` on both (the request replaced, as in the forced
  repro).

The same command on the fixed tests (commit `30a10f1f8`) passed 150 of 150, at
a lower load (about 15), so the two Linux runs aren't like for like.

### Windows

The worker had no Windows box; the lead ran these on GH CI.

- First failure: run 46221908285, windows job. It has only the old message; the
  file's four other tests passed there.
- **Repro without the fix:** draft PR #21 (`ci/t2233-windows-repro`: mac/main
  `effd6635e`, the Windows Clippy fix `5709659ce`, and `5b625db97`'s report with
  no fix), run 46300231212, windows job 141463222479, running the
  `--stress-count 150` command above. 118 iterations passed and 32 failed:
  - `hints_lenses_and_actions_come_from_both_servers` in 21, "timed out waiting
    for both servers' hints", always `hints []` with both lenses. 18 had
    `inlayHint asked 0, answered 0` on both servers (neither opening seen before
    `wait`), 3 `asked 1, answered 1` on both (the request replaced).
  - `hint_changed_by_add_on_index_shows_at_next_poll` in 19, "timed out waiting
    for the hints", `asked 0` on both servers, `hints [], lenses []` (its
    servers provide hints alone). `open_style`'s draw covers it too.
  - The other five tests passed all 150.
- **With the fix, stressed:** draft PR #23 (`ci/t2233-windows-fixed`,
  `ae6cebc89`: the same base, `tests/lsp_add_ons.rs` identical to this
  card's), run 46307193411, windows job 141485131424, same command. All 150
  iterations passed, 7 tests each, with no timeout:
  `hints_lenses_and_actions_come_from_both_servers` and
  `hint_changed_by_add_on_index_shows_at_next_poll` 150 of 150 (21 and 19
  failures in #21). The slowest single test took 1.666 s.
- With the fix in a full Test run: draft PR #20 (`ci/t2233-windows`,
  `3119ae68e`: the same base and test file), run 46286017186, windows job
  141418714418. The target test passed (0.619 s), as did the other
  `lsp_add_ons` and `lsp_rename_add_ons` tests. The job as a whole fails: 15
  failures are in all of PRs #16-#20, and two in #20 alone
  (`extension_install_dialog` namespace-registered and `update_check_channel`
  stable-channel) are in integration test binaries that don't compile
  `tests/lsp_add_ons.rs`.

A recurrence now reports what arrived. The commit before the fix, `5b625db97`
("the add-on tests' timeout names what each server was asked"), carries the
report alone.

### macOS and Linux

Only a test file changes, with no platform-gated code. In PR #20's run, every
`lsp_add_ons` and `lsp_rename_add_ons` test passed in both jobs:

- macOS (job 141418714386): 12614 passed, 1 failed,
  `tests::lsp::a_missing_python_server_says_how_to_install_it`, which also
  fails in the macOS jobs of PRs #17 and #18, without this change.
- Linux (job 141418714437): 2 failed, `fe-terminal` `pty_host`'s socketpair test
  and `remote_no_ai`'s chat-key test.

### Changes

- `AddOns::until` keeps its signature; its panic now adds `AddOns::arrived`:
  per server, hint, lens, lens-resolve and code-action requests asked and
  answered, then the active editor's hints and lenses.
- `AddOns::open_style` draws once after both fakes have the `didOpen`. The
  manager activates an opening before sending it, so that draw sees both, and
  the one request `wait` fires goes to both (the `asked == 1` asserts hold).
- Reused: `AddOns::draw`, `AddOns::asked`, `hints`, `lenses` and
  `FakeServer::records`. `fe_lsp::fake` is unchanged.
