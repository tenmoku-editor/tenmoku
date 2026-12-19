---
task_uid: "01ma5nxg0y039rxprn7sn3hm67"
task: "T2593"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fastedit tests restore_windows::tests::restored_windows_open_after_the_first_frame and ::restored_windows_open_without_a_frame_after_a_second pass"
    required: true
    manual: false
  - id: "C2"
    text: "fastedit tests restore_windows::tests::the_first_window_stays_active and ::a_handoff_for_a_restored_folder_waits_for_its_window pass"
    required: true
    manual: false
  - id: "C3"
    text: "fastedit integration tests in tests/reopen_last_session.rs pass unchanged"
    required: true
    manual: false
  - id: "C4"
    text: "PERF.md § Startup records first frame presented and restored windows opened, before and after, over 5 warm folder and 5 no-argument launches with \u003e= 3 saved windows on the M3 Max (manual)"
    required: true
    manual: false
---

# Restored windows open after the first window's first frame is presented (1 s fallback), behind it, before handed files and handoffs are served

## Problem

A launch that restores several saved windows builds every one of them before
the first window is on screen. In the run callback (crates/fastedit/src/main.rs),
after the first window opens (main.rs:1428-1459), the loop at main.rs:1534-1552
calls `cx.open_window` and `new_workbench_at` for each other saved window, each
creating an `NSWindow`, its renderer and a whole workbench (panes, docks, the
restore of its tabs). All of it runs inside `Application::run`'s callback, so the
first window's first frame request, and with it the first presented frame, waits
for all of them. A folder launch on a root with saved windows and a launch with
no argument (the last quit's windows, up to `MAX_RESTORED`) are the cases. A file
launch restores nothing (crates/fastedit/src/reopen.rs:73) and is unaffected.

Fast startup is a signature feature: the first window should be on screen
before the others are built.

## Change

1. Move the loop at main.rs:1534-1552 into a function in a new module
   crates/fastedit/src/restore_windows.rs:
   `open_after_first_frame(first: WindowHandle<Workbench>, windows:
   Vec<LaunchWindow>, settings, theme, capabilities, cx) -> Task<()>`. It opens
   the restored windows once the first window's first frame has been presented:
   register `on_next_frame` on the first window and, from it, spawn a task (it
   runs after that frame request returns, which is after presenting, as
   crates/fastedit/src/perf.rs times "first frame presented"). If no frame comes
   within 1 s (a locked screen stops frame requests), open them anyway.
2. Each restored window opens as today (`window_options`, its saved bounds,
   `new_workbench_at`, `watch_window`, the same error log), one per main-thread
   turn rather than all in one, so the first window keeps drawing between them.
   They open without taking key status, and the first window is activated again
   after the last, so the launch's own window (the newest saved one) stays key.
3. Keep every effect that depends on those windows after them, in today's
   order: the launch's remote targets (main.rs:1554), `open_documents(&handed)`
   (main.rs:1558), the open-document listener (main.rs:1559-1567) and the
   handoff loop (main.rs:1569-1576) start once the restored windows are open, so
   a file or a handoff for a restored window's folder goes to that window, never
   to a second window on the same root. `cx.activate(true)` (main.rs:1577) stays
   where it is. The `LayoutStore` claims the windows hold are already taken in
   `launch_windows` (main.rs:1250) and stay held while waiting, so no other
   process can take those layouts meanwhile.
4. `--perf`: with card 1's spans in, the "restored windows opened" milestone
   now comes after the first frame presented. Measure five warm folder launches
   and five no-argument launches with at least three saved windows, before and
   after, as card 1 does, and record both in PERF.md § Startup.

## Tests

New file crates/fastedit/src/restore_windows_tests.rs, declared as `mod tests` from
restore_windows.rs, on GPUI's test platform with the `tests::WATCH` stand-in
watchdog main.rs's tests use:

- `restored_windows_open_after_the_first_frame`: with three saved layouts, no
  restored window exists until the first window has drawn and presented a
  frame; then all three are open, each with its saved tabs.
- `restored_windows_open_without_a_frame_after_a_second`: with no frame
  requested, advancing the clock by 1 s opens them.
- `the_first_window_stays_active`: after they open, the active window is the
  first window.
- `a_handoff_for_a_restored_folder_waits_for_its_window`: a handed document
  under a restored window's folder opens in that window, and the app has one
  window on that folder.

Existing crates/fastedit/tests/reopen_last_session.rs passes unchanged.

## Implementation notes

- New `crates/fastedit/src/restore_windows.rs`; reuses `window_options`, `saved_bounds`,
  `new_workbench_at`, `watch_window`, and in tests `tests::{WATCH, wait_for, window_files}`
  from main.rs (the last two now `pub(super)`).
- The first window is activated after each restored window, not only after the last:
  on macOS an unfocused new window is still ordered in front, and it should open behind.
- With nothing to restore, the task is ready at once and no frame is waited for. The
  remote targets, handed documents and listeners now start in a spawned task, one turn
  after the launch callback.
- Card 1 (T2591, `--perf` spans) hasn't landed, so there is no "restored windows opened"
  milestone in `--perf`. PERF.md's numbers come from temporary timing lines, taken with
  the screen locked.
