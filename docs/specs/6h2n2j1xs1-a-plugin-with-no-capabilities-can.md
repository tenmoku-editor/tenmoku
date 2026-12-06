---
task_uid: "01m8xg28jeyetehc6h2n2j1xs1"
task: "T516"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A guest's log message reaches the host's callback as at most 16 KiB plus a marker naming the bytes dropped"
    required: true
    manual: false
  - id: "C2"
    text: "A plugin's kept log is at most 1000 lines and 1 MiB, oldest dropped first"
    required: true
    manual: false
  - id: "C3"
    text: "A status item's text is cut at 256 chars and its tooltip at 4 KiB"
    required: true
    manual: false
---

# A plugin with no capabilities can exhaust the editor's memory through log.log: cut a log message at 16 KiB at the host boundary and give each plugin's log a byte budget (security review 2 P2)

Security review 2 (2026-12-01), finding P2. Medium-low (a plugin with no capabilities can exhaust the editor's memory and fill the log file).

## The gap

`log.log` takes a string of any length (`kiln/crates/kiln-plugin/src/bindings.rs:151-154`). The host formats it into the app log and keeps it (`crates/fe-workbench/src/plugin_host.rs:2663-2664`); the per-plugin log keeps the last 1000 lines with no byte cap, and survives the plugin's unload (`crates/fe-workbench/src/plugin_log.rs:69-80`). A plugin's store is capped at 64 MiB, so each call can carry tens of MiB: 1000 of them is tens of GiB on the host side, outside the store limiter.

The same shape, capped by count but not bytes: a status item's `text` and `tooltip` (`crates/fe-plugin/src/status.rs:118-131`).

## The fix

At the host boundary in kiln-plugin (so every embedder gets it): a log message is cut to 16 KiB at a char boundary, with a marker saying how many bytes were dropped, before the embedder's callback sees it. In `plugin_log.rs`: a byte budget per plugin (1 MiB) beside the line count, dropping the oldest lines past it. Status item text is cut to 256 chars and a tooltip to 4 KiB in `status.rs`. Add the limits to `kiln/crates/kiln-plugin/src/limits.rs` and docs/plugins.

## Tests

New files: `kiln/crates/kiln-plugin/tests/log_cap.rs` (a guest logging 1 MiB reaches the callback as at most 16 KiB plus the marker; use the fixtures `tests/hostile.rs` uses) and `crates/fe-workbench/src/tests/plugin_log_budget.rs` (2000 lines of 16 KiB keep at most 1 MiB).

## Implementation notes

- Cut at the host boundary in `kiln-plugin` `bindings.rs` (`cap_log_message`), limit in `limits.rs`.
- Byte budget added to `PluginLogs::push` in `plugin_log.rs`; the newest line is always kept.
- Status caps in `fe-plugin` `status.rs`; no existing helper to reuse.
