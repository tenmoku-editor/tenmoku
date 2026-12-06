---
task_uid: "01m94r7p3x223r5ekrzeq8gzcm"
task: "T830"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "first_party_paths_goto_resolves_inside_root_only waits for definitions without drawing while a plugin call is in flight, and still checks inside-root, through-link and outside-root resolution under the real 100 ms deadline The same holds for first_party_paths_windows_style_paths_map_through_guest_paths (it uses the same definitions()/found helpers; it timed out waiting for a definition in T2364's finish gate, 12-05)."
    required: true
    manual: false
  - id: "C2"
    text: "20 consecutive runs of the first_party_paths binary pass under parallel fe-workbench load, with no plugin Stopped(Timeout)"
    required: true
    manual: false
---

# Flaky tests: fe-workbench first_party_paths goto_resolves_inside_root_only and windows_style_paths_map_through_guest_paths: Paths is unloaded at the 100 ms plugin deadline under load (Mac T2363)

Flaky test: `fe-workbench::first_party_paths first_party_paths_goto_resolves_inside_root_only` (crates/fe-workbench/tests/first_party_paths.rs, landed today with T1715) failed in Mac T2177's finish gate (run 01m91gjh5xp1kcwjbxpw2z07sm, test stage) at load ~40, after 34.8 s. It panicked at first_party_paths.rs:225 with `timed out waiting for a definition` (the 30 s `until` in `found`). The `plugin_states` dump shows `tenmoku.paths` `Stopped(PluginDiagnostic { reason: Timeout, "a call ran past its 100ms deadline" })`, and the hints were already empty. T2177's diff has nothing to do with it.

Cause (same class as T2360): kiln-plugin's 100 ms wall-clock `CALL_DEADLINE` also counts imports that hand work to the main thread. Go to Definition reaches the plugin's `locations` (extensions/plugins/paths/src/lib.rs). That calls `at` -> `document` -> the `buffer::read` import -> fe-workbench plugin_bridge.rs `Buffers::snapshot` -> `on_main`, which waits on a `Handoff` until the call's deadline. `inlay_hints` goes through the same `document` read. In this `#[gpui::test]` the main thread is the test thread, and the handoff runs only inside `cx.run_until_parked()`. The test's `definitions()` waits for its spawned navigation thread with `self.until("the definitions", ...)`, and `until_asking` calls `fe_test_support::draw` on every lap (park, `window.draw`, park), then `advance_clock(50 ms)` and a 5 ms sleep. `found` wraps that in a second drawing `until` and asks again until there is an answer. A handoff queued during a debug `window.draw` on a loaded Mac waits more than 100 ms, so the host unloads the plugin for a stall that isn't its own. After that every ask returns nothing until the timeout.

Fix (test-only, first_party_paths.rs): keep the real 100 ms deadline, and don't draw while a plugin call is in flight:
- In `definitions()`, wait for the navigation thread without drawing: loop `cx.run_until_parked()` (it serves the handoff) with a short sleep (e.g. ~1 ms) until `asked.is_finished()`, under a 30 s deadline that panics with the same `plugin_states` dump.
- In `found`, retry `definitions` on that loop, not through the drawing `until`.
- Draws are fine in setup and in `until_hinted`. Once the hints have settled, nothing between the goto checks should draw.
- Every assertion keeps its meaning: other.js is found; `inner/../target.js` resolves to real/target.js through the link; `../../outside` and `./link.txt` find nothing; other.js is found again.

If repeated loaded runs still show `Timeout`, check whether hint requests from the editor are what overruns, and make the remaining `until` laps cheaper. Don't raise the deadline, and don't add a public limits hook to fe-workbench.

Out of scope (already flagged under T2360): in the app, a main-thread stall of more than 100 ms during `buffer.read` also unloads the plugin. That is the limits.rs policy, and this card doesn't change it.

No regression test (test-only fix). Prove it with 20 consecutive runs of `cargo nextest run -p fe-workbench --test first_party_paths` while a parallel `cargo nextest run -p fe-workbench` loads the host, with no plugin left `Stopped(Timeout)`.

## Implementation notes

- `definitions()` now waits for the navigation thread with `run_until_parked()` plus a 1 ms sleep, no draw. `found` retries it in a plain loop. A new `assert_before` helper holds the shared timeout dump and is also used by `until_asking`.
- Reused: the existing `until_asking` dump, extracted rather than copied.
- 20 consecutive `first_party_paths` runs passed under a parallel `cargo nextest run -p fe-workbench`, with no `Timeout`.
