---
task_uid: "01ma5yqvw916wgdvzxdam0hggk"
task: "T2618"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The test passes 50 consecutive runs under load (CPU stress or a parallel nextest of fe-remote-client), with the run counts in Implementation notes"
    required: true
    manual: false
  - id: "C2"
    text: "Only crates/fe-remote-client/tests/remote_process_resume.rs changes"
    required: true
    manual: false
---

# Flake: fe-remote-client remote_process_resume output_cut_inside_a_frame_arrives_once_and_in_order fails under load: spawn gets ConnectionAborted (failed to fill whole buffer) on a link being dropped

## Problem
`fe-remote-client::remote_process_resume output_cut_inside_a_frame_arrives_once_and_in_order` failed once in the stack 320 gate under load (12-19 ~01:10Z, 14852 tests, load ~13-20) and passed 5/5 alone. The stack touched no fe-remote-client or tenmoku-server code.

Failure: `crates/fe-remote-client/tests/remote_process_resume.rs:43` — `client.remote.spawn(spec).unwrap()` got `Err(ConnectionAborted, Lost(Io("failed to fill whole buffer")))`. Server log just before: session 85d9962c205c lost its link (peer closed), re-attached, lost its link again, then a fresh session 4111150784c7 started and lost its link 40 ms later. So the spawn went out on a link that was being dropped or had just been replaced.

Log: ~/.local/share/fastedit-lead/gate-stack-320.test.log (search the test name).

## Do
Find why the spawn sees a dead link under load: a test that cuts the link and spawns before the client has re-attached (fix the test to wait for the resume it expects), or a client race where spawn uses a link already lost.
- Test-only cause: fix the test; prove with repeated runs under load (e.g. 50 runs beside `stress -c 10` or a parallel nextest of the crate), note the numbers in Implementation notes.
- Production cause: block with a note (`rgt task block --note`) asking for a respec to a bugfix with a regression test; don't change src/ under this card.

## Implementation notes

**Cause (test only).** The cut severs the link once 60,007 (or 150,011) inbound
bytes have crossed, and the program wrote its output at once. Under load those
bytes could cross before `spawn` returned, which then refuses the lost link
(`Listed::new`), as designed. A temporary 200 ms sleep in `spawn` reproduced the
reported error on every try (1 of 1), and the fixed test passed with it in place.

**Fix.** The program waits for a `start` line, written after `spawn` returns and
both pipes are watched. Reused the test's existing `Reading` and stdin pipe.

**Proof.** `cargo nextest run -p fe-remote-client --stress-count 50 --no-fail-fast`
(242 tests per iteration, load average 55–85): this test passed 50/50. 49 of 50
iterations were fully green.

**Follow-up for the lead.** In iteration 6,
`reconnect a_stale_token_gets_a_fresh_session` failed at
`crates/fe-remote-client/tests/reconnect.rs:104`: "the daemon's serve_link did
not see its link cut within 20 s". This is the test T559 worked on. Not touched
here.
