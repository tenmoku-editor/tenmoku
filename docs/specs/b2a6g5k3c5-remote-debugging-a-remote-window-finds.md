---
task_uid: "01ma1vfgmrrvr2rkb2a6g5k3c5"
task: "T550"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "In a remote window whose host has a debug adapter on its PATH that this machine lacks, Start Debugging launches that adapter on the host through RemoteAdapterLauncher; tested in crates/fe-workbench/src/tests/remote_debug_discovery.rs with a fake host whose adapter path differs from any local one."
    required: true
    manual: false
---

# Remote debugging: a remote window finds its debug adapter on the host, not through this machine's registry (T2344 F1) (Mac T2524)

Split from T2344 (lent to argon as T546), review round 2 finding F1, carried here so T2344 can land on the stream-level behaviour.

A debug session started from a remote window still resolves its adapter through this machine's adapter registry: `launch_debug` (crates/fe-workbench/src/debug_session/launch.rs) looks the adapter up in the local fe-dap `Registry`, rewrites bare commands to local absolute paths, and rejects adapters that exist only on the remote host. T2344 makes remote windows start adapters through `RemoteAdapterLauncher`, but the command it is handed is still the local one.

Make adapter discovery host-aware: in a remote window, the adapter's command is looked up on the remote host (through the window's ProcessHost / login PATH there, as remote language servers do), not rewritten to a local path, and an adapter installed only on the host is accepted. Local windows behave exactly as today.

Design: docs/decisions/j8wvgszah0-remote-development.md (D § 11 debug row). Survey first: trace the launch path from Start Debugging in a remote window down to the call that spawns the adapter. The false-pass trap from T2055: an in-process server serving `Hosts::local()` serves this machine's files and commands, so a local path can look like it works remotely; the test host must not have the adapter where this machine has it.
If the change needs a file outside the scope, stop and ask the lead for a respec. Linux-OK.
