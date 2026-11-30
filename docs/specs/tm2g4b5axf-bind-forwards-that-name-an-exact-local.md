---
task_uid: "01m8j62jm5c3zq2gtm2g4b5axf"
task: "T477"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "A setting that falls back never takes a port another setting names explicitly, whatever the settings order (crates/fe-remote-client/tests/port_forward.rs)"
    required: true
    manual: false
---

# Bind forwards that name an exact local port before the ones that may fall back, so a fallback never takes another setting's port (T440 follow-up, Mac T2065)

# Exact-port forwards bind before fallback ones

From the Mac lead (stack 276 note, T440 follow-up). `bind_from` (crates/fe-remote-client/src/remote/forward.rs) scans upward from a setting's local port. A setting that may fall back can therefore take a port another setting names explicitly, depending on settings order (macOS hands out adjacent ephemeral ports, so port_forward `remote_ports_are_forwarded_on_every_connect` hit it).

Bind the settings that name an exact local port before the ones that may fall back, so a fallback never takes a port another setting asks for. Keep the settings' reported order unchanged. Test-only fix of the existing test (`local = free_port()` before the host_app() calls, Mac c4acf81fd) arrives with the sync and is not part of this task.
