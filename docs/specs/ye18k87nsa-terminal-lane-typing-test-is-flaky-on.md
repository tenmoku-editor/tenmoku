---
task_uid: "01m7vhpnf485az6dye18k87nsa"
task: "T2030"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "a_terminal_lanes_own_tab_is_silver_blue_and_writable waits for ready before typing, retypes the line about once a second up to 20 s, and its timeout message includes the screen text"
    required: true
    manual: false
  - id: "C2"
    text: "GH CI windows Test passes terminal_panel::terminal_lane_tests::a_terminal_lanes_own_tab_is_silver_blue_and_writable"
    required: true
    manual: false
  - id: "C3"
    text: "macOS and Linux runs unchanged; tests only"
    required: true
    manual: false
---

# Terminal lane typing test is flaky on Windows: wait for ready, retype until answered, show the screen on timeout (a_terminal_lanes_own_tab_is_silver_blue_and_writable)

# Terminal lane typing test is flaky on Windows: the typed line gets no answer within 5 s

`fe-workbench terminal_panel::terminal_lane_tests::a_terminal_lanes_own_tab_is_silver_blue_and_writable` failed once in five GH CI windows Test runs (main's run of 29c702520: "timed out waiting for the program's answer", terminal_tabs_tests.rs:60, 5.996 s); it passed in about 1.4 s on the four T1976 runs (r1, r2, r3, r4).

The lane session runs Git for Windows' `sh.exe -c "printf '\033]133;C\007ready\n'; while read l; do echo got:$l; done"` in ConPTY. The test waits for the spinner (OSC 133;C), types `hello` + enter at once, then waits 5 s (`until`) for `got:hello`. It never waits for `ready`, and the failure doesn't show the screen, so the cause can't be read from the log. Likely: the keys reach ConPTY before the MSYS shell has set up its console input (or the shell is slow on a loaded runner), and the line is lost or late.

Fix (test only, crates/fe-workbench/src/terminal_lane_tests.rs):
- Wait until the screen shows `ready` before typing (as the agent-terminal test does).
- Retype the line (`hello` + enter) about once a second until `got:hello` shows, with a 20 s deadline like `until_tabs`, and put the screen text in the timeout message.
- macOS and Linux runs unchanged.

If the screen shows the line arriving after `ready` and still no answer, or typed keys lost after the shell is reading, stop and report it for a bugfix card (a fresh Windows terminal dropping keys would be a production bug).

## Implementation notes

- The new waits run on Windows only (`cfg!(windows)`); macOS and Linux keep
  the single submission and 5 s wait (review round 1, F1).
- Both waits (`ready`, then `got:hello`) reuse `until_tabs`
  (`terminal_tabs_tests.rs`) unchanged, passing the screen's lines as its
  "tabs": 20 s each, and the timeout prints the screen. `type_in` and `screen`
  are reused as they were.
- The earlier spinner wait is unchanged (5 s, no screen text); it passed in the
  run that failed.
- Because the line is retyped, a passing run doesn't show whether an earlier
  line was lost after `ready`. The cause of the one Windows failure is still
  unconfirmed.
- The `std::time` import also shortens two paths in the agent-terminal test;
  its behaviour is the same.
