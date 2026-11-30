---
task_uid: "01m8ppgjh7gyytya1f1s8azt0r"
task: "T438"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Flaky under load: fe-remote-proto mux_bulk_window a_capped_link_sizes_a_bulk_window_to_twice_its_bdp_and_stays_full (window read once after a fixed 5 s drain; T2100's fix did not hold) (Mac T2248)

Failed once under load (~91) in a gate-stack nextest run on 11-30; passes 3/3 alone. T2100 (77da1dcad) removed the wall-clock rate checks, but the window is still read once after a fixed take_for(5s). The bulk window is 2 × measured delivery rate × min RTT, best of the last 3 heartbeat intervals (state.rs:654-663), so a starved reader shrinks it toward MIN_WINDOW: under 0.5×bulk_window(CAP, rtt) and under one BDP. Replace the fixed drain and single read with a loop that keeps draining until the window is within 0.5..1.25 of bulk_window(CAP, rtt.min), with a generous deadline (like the sibling tests' 30 s loops), then run the BDP check on that window. Keep the other tests' assertions as they are. Test-only: no change under src. Proven by repeated runs of the test under load (for example a full-workspace nextest alongside a CPU hog, then 20+ reruns), not by a regression test.
