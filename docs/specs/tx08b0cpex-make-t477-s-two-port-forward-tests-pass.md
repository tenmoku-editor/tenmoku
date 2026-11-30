---
task_uid: "01m8pxaxes8vcsk2tx08b0cpex"
task: "T495"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "fallback_never_takes_an_explicit_ports_neighbour and two_mapped_settings_keep_each_others_ports_in_either_order choose their adjacent ports so a macOS ephemeral allocation can't take the port the exact-port setting binds, and still pass on Linux"
    required: true
    manual: false
  - id: "C2"
    text: "no test in the fe-remote-client port_forward suite is removed or renamed"
    required: true
    manual: false
---

# Make T477's two port_forward tests pass on macOS: adjacent_pair's port+1 is taken by macOS's ordered ephemeral ports before the exact-port bind (Mac T2065)

# Make T477's two port_forward tests pass on macOS

T477 (Mac T2065 follow-up, landed on argon main as 4f3696a3) adds two tests that fail deterministically on macOS (3/3, run alone, from the Mac lead's stack-285 gate; they pass on Linux):

- `fe-remote-client::port_forward fallback_never_takes_an_explicit_ports_neighbour` (tests/port_forward.rs, `assert_eq!(got.local.port(), local)`): left 62126 right 62124; 63330/62766; once `list.len()` 1 vs 2.
- `two_mapped_settings_keep_each_others_ports_in_either_order`: left 64130 right 63342; 64912/64170; 49167/49163.

So on macOS the setting that names an exact local port doesn't get it: it lands above, or only one forward binds.

Working hypothesis (can't be run here): `adjacent_pair()` binds an ephemeral port and probes port+1 by binding and dropping it. macOS hands out ephemeral ports (49152-65535) in ascending order, so another allocation (a connection's source port, a `host_app()` listener, a parallel test) takes the just-freed port+1 before the Forwards bind it. Linux's random ephemeral ports hide it (the same class as the c4acf81f `free_port()` ordering fix in T2065's own test). The fix to try first: choose the pair from a range outside both platforms' ephemeral ranges (below 32768, e.g. scan upward from a pid-derived base in 20000-30000), holding the lower listener and probing the upper, and keep everything else as it is. If the fault is instead in forward.rs's exact-port bind (127.0.0.1 versus localhost, SO_REUSEADDR on Darwin), fix that, and say which it was.

Reason about Darwin carefully: nothing here can be run on macOS. Keep the tests' intent (a fallback never takes another setting's port, in either settings order) and keep every test's name, so the Mac's gate sees the same list.
