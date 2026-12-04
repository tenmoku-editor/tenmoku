---
task_uid: "01m90tk59qtwnwm81q2eb8hnwd"
task: "T813"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-workbench --test first_party_todos passes"
    required: true
    manual: false
  - id: "C2"
    text: "20 consecutive runs of the first_party_todos binary pass while another full fe-workbench test run loads the machine"
    required: true
    manual: false
---

# Flaky test: fe-workbench first_party_todos_panel_lists_and_opens times out under load when the todos plugin overruns its 100ms call deadline

Flaky test: `fe-workbench::first_party_todos first_party_todos_panel_lists_and_opens` (crates/fe-workbench/tests/first_party_todos.rs). It failed the helium sync gate of mac fb2c370df (run 01m90r2e5nzq1jec0p5m7xds0q, load ~100-150) after 81 s: panicked at first_party_todos.rs:314 "timed out waiting for the place", with the tenmoku.todos plugin stopped because "a call ran past its 100ms deadline". Alone on the same tree it passed 3/3 in 7-8 s at load ~35. Neither side of the sync changed the test, fe-plugin, kiln-plugin or the todos extension.

Find why a debug-build plugin call overruns its 100 ms deadline under load, and make the test tolerant of that (e.g. a test-only longer call deadline through an existing settings or host seam), without weakening what it checks. If the fix has to be in production code (a real race), say so in Implementation notes and add a regression test.

Prove it with repeated runs of the first_party_todos binary while another full fe-workbench test run loads the machine.

## Implementation notes

- Cause: the 100 ms call deadline (kiln-plugin limits.rs `CALL_DEADLINE`) is wall-clock and includes the time a host import waits for the main thread (fe-workbench plugin_bridge.rs `Buffers::on_main` waits until the call's deadline). Double-clicking an item makes the plugin's `on_event` call `navigation::open`, while the test's main thread is redrawing the panel's 1,205 rows in a debug build. Temporary probes, on a lightly loaded machine: a draw took 8-25 ms, `on_main` waited 10-30 ms, and the calls that waited took up to 45 ms. Load that stretches this two to ten times unloads the plugin, and the awaited place never opens.
- This is the deadline working as designed against a slow main thread, not a race, so there is no production change and no regression test.
- Fix: the test binary's `PREVIEW` settings now give `tenmoku.todos` `call_deadline_ms = 1000` (the ceiling) through the existing `[extensions.plugin_limits."<id>"]` user setting, the route T794 used. It is in `PREVIEW` so `set_settings` rewrites keep it. A probe confirmed the loaded plugin's calls ran under a 1 s limit. What the tests assert is unchanged.
- Reused: the `plugin_limits` setting (fe-config settings.rs `PluginLimitsSettings`); no new helper.
- Proof (24 cores): 20 consecutive `cargo nextest run -p fe-workbench --test first_party_todos` runs, 9/9 passed in each, while `cargo nextest run -p fe-workbench -E 'not binary(first_party_todos)'` looped alongside (4,467 passed in each of its two runs). 1-minute load average at the start of each run was 38-65. The original failure was at about 100-150, which these runs did not reach.
