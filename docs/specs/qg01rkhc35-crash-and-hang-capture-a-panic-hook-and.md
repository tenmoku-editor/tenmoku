---
task_uid: "01m90nvsy1zbpzavqg01rkhc35"
task: "T807"
rev: 4
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-platform tests/crash_report.rs: a panic on a thread with the hook installed writes one report in the given folder with the version, OS and arch, location, a backtrace and the last recorded command ids. Its message is recorded only when it matches one of an allowlist of standard library panic message templates, with every number in it removed; any other message (a Display-formatted panic!, a \u0026'static str or panic_any payload) is recorded as a fixed withheld line. The thread is recorded as main or omitted, never by its name. A command run with a string argument leaves no argument text in the report, and paths under the home folder read ~. Tests cover Display-formatted document contents, a static payload, a named thread, ../ traversal and two paths in one word (review F1)"
    required: true
    manual: false
  - id: "C2"
    text: "The watchdog, driven by a test clock and heartbeat, writes one hang report once the main thread's heartbeat is 500 ms stale and records the total duration when it resumes; a 400 ms stall writes nothing Each completed stall is kept until its own report is written, with its own start and total duration; nothing folds or discards a completed stall before then, and the 20-report retention cap applies only to written reports. A test with more than 20 distinct stalls and delayed and partly failing writes ends with a report for each stall, the newest 20 kept (review 01m96zjk F14)"
    required: true
    manual: false
  - id: "C3"
    text: "At most 20 reports are kept, the oldest removed; a reader lists unseen reports and marks one seen (for the next card)"
    required: true
    manual: false
  - id: "C4"
    text: "fastedit installs the hook and watchdog at launch, after the log file, writing under the state dir's crashes/ folder; the panic still reaches the log as today"
    required: true
    manual: false
---

# Crash and hang capture: a panic hook and a main-thread watchdog write a report (version, OS, stack, last command ids, no file contents) to the state dir (T2122 §4) (Mac T2292)

# Crash and hang capture (T2122 §4, part 1)

Parent spec: T2122 §4. Today a panic or a stalled main thread leaves nothing
the user can send. kiln-platform's `frame_watch` runs on the main thread, so
it can't see the main thread stall. This watchdog is a separate OS thread.

- **Panic hook**, chained to the one before it: writes
  `<state>/crashes/<time>-panic.toml` with the version, OS and arch, the
  thread (`main` or omitted), the message only when it matches a standard
  library panic template (numbers removed; otherwise a fixed withheld line)
  and location, `Backtrace::force_capture()`, uptime, and the last 50
  command ids seen by `kiln_platform::commands::observe_invocations` (ids only:
  arguments can hold text).
- **Hang watchdog**: the main thread bumps a heartbeat each frame, keystroke,
  window activation and on a recurring main-thread task. While a window is
  open and the app is active, a heartbeat
  500 ms stale writes `<time>-hang.toml`, updated with the total duration when
  it resumes. Include the main thread's stack where the platform allows it;
  otherwise leave it out.
- Nothing from files, no file paths outside the app's own, and nothing sent
  anywhere. The next card offers the report to the user.

## Known limits

- gpui-pre has no per-runnable dispatcher hook, so the heartbeat can't beat at
  each foreground runnable. A main queue kept saturated by other foreground
  work for 500 ms, with the heartbeat task unable to run, is reported as a
  hang. That is a real stall from the user's side and is accepted here (review
  e554ay F3, the person's decision 12-06). Beating at the runnable boundary
  needs a gpui-pre dispatcher hook: follow-up T844.

## Implementation notes

- `kiln_platform::crash_report`: `CrashReports` is the folder (write,
  `list`/`unseen`/`mark_seen`, kept to 20); `install_panic_hook` chains to
  the previous hook, which runs first so the panic reaches stderr (the log
  file) as before; `record_commands` observes
  `commands::observe_invocations` (reused) and keeps the last 50 ids in a
  process-wide ring; `Heartbeat` + `HangWatchdog` on a `Clock` trait, so
  tests drive them by hand; `watch_main_thread` / `start_heartbeat`,
  `watch_window_activation` and `beat` are the GPUI side.
- Reports are hand-written TOML (kiln-platform has no `toml` dependency and
  its Cargo.toml isn't in scope); checked to parse with Python's `tomllib`.
- What a report may hold (rev 2 C1, review F1). No text of a panic's
  payload, formatted, `&'static str` or `panic_any`, nor of a thread's
  name, is copied into a report. The message is read from
  `crash_report::STD_MESSAGES`, a list of the standard library's panic
  messages with their numbers left out (`unwrap` on `None` or `Err`, index
  and slice bounds, arithmetic overflow, `RefCell` borrows, `assert!` and
  `assert_eq!`, `todo!`/`unimplemented!`/`unreachable!`): the payload's
  first line, its digits removed and spaces made single, is matched
  against it, whole or, for an entry ending in `:` or `;`, at its start
  (the value after it, a string's or an error's text, is left out). Any
  other message is the fixed `WITHHELD` line. The thread is written as
  `main` when it's the thread that installed the hook under that name, and
  left out otherwise. Source paths, the location and each backtrace
  frame's `at`, are the build's. Each has its `.` and `..` resolved first
  (rev 2 review F1), so nothing kept climbs: a relative one that stays in
  the workspace is kept, and one given whole, or climbing out, reads from
  its crate's folder, the one before its last `src`
  (`gpui-pre-0.3.9/src/app.rs`, `std/src/panicking.rs`), or its file name
  with no `src`. The whole report
  then has the home folder read `~`. The round-1 redaction of quoted
  strings and outside paths is gone with it, and with it the app-folder
  list (`with_app_folder`) fastedit passed.
- Repeated panics (F2): a panic raised again where one was reported this
  run rewrites that report with its own thread, message and backtrace and
  `count = n`, so a panic caught and recovered from on each keystroke can't
  push every other report out of the 20, yet the latest panic there, as a
  crash after recovered ones, is what the report says. A place is
  remembered only once its report is written, so a failed write leaves the
  next panic there reported, and once its report is seen or gone the next
  is a new one. The hook's locks are waited on, not tried, so concurrent
  panics take turns; a panic inside the hook aborts before the hook runs
  again, so the waits can't be on the thread's own hold.
- The heartbeat (F3) is beaten after each frame (fastedit chains
  `crash_report::beat` into `fe_workbench::AfterFrame`, which now composes
  with the a11y dump's hook through `add_after_frame`), on each keystroke
  (`observe_keystrokes`), on each window's activation change
  (`watch_window_activation`, which also sets watching at once, so a stall
  right after activation is a hang) and on a window closing, and from a
  main-thread task every 100 ms while a window is active, every second
  otherwise. Watching is on while one of the app's windows is active.
  GPUI has no hook on each foreground task (`ForegroundExecutor` ignores
  priority and runs main-thread runnables through the platform's queue),
  so the task's own wake-up stands in for foreground work that draws no
  frame and takes no input. The monotonic clock stands still during
  system sleep.
  Review round 2's F3 (beat at each foreground runnable) was disputed by
  the lead: a main queue saturated for 500 ms is a real stall, and
  gpui-pre has no per-runnable hook and is outside the card's scope.
- Known limit (rev 3, review e554ay F3, the person's decision 12-06): the
  heartbeat can't beat at each foreground runnable, as gpui-pre has no
  per-runnable dispatcher hook. A main queue kept saturated by other
  foreground work for 500 ms, with the heartbeat task unable to run, is
  reported as a hang, which is a real stall from the user's side. Beating
  at the runnable boundary needs a gpui-pre dispatcher hook: follow-up
  T844. No code change was made for it.
- The folder (F4-F6): a report is named `<UTC stamp>[-<n>]-<kind>.toml`,
  `n` one past every report of that millisecond, seen or not, so names are
  never reused and the list sorts by (stamp, n), not the file name. Every
  change to the folder, a new report, a rewrite, pruning and `mark_seen`,
  holds its `.lock` (`File::try_lock`, across threads and processes,
  waited for briefly), and without it does nothing (rev 2 review F4, F9):
  a new report not written then (as for a panic inside a write holding
  the lock) is reported to stderr instead. So a name checked free is still
  free for its rename, a new report is written beside its name and renamed
  in, whole, and `mark_seen` is a plain rename onto a name checked free, on
  any file system, hard links or not. An open hang's update finds its
  report where it is, unseen or marked seen since, and never makes an
  unseen copy again.
- The heartbeat keeps, itself, each stall a beat ends while watched (from
  the beat before to the beat after, 500 ms or more): a stall that starts
  and ends between two polls is still reported (resumed, with its
  duration; rev 2 review F10), and an open hang ends at the first beat
  after it, however many come before the watchdog looks (F7).
  The heartbeat's last beat, watching flag and ended stalls sit behind one
  lock, which a beat and the watchdog's look each hold, so a beat lands
  wholly before or after a look and the look sees them together (rev 3
  review F11). Each stall that ends between looks is written as a report
  of its own, with its own start and duration (round 2 F14). The watchdog
  first matches an open hang to the first stall the heartbeat kept since
  the look that opened it, before anything else is done with the backlog
  (F13). Every completed stall is kept, by the heartbeat until the
  watchdog takes it and by the watchdog until its own report is written,
  oldest first (rev 4 C2, review 01m96zjk F14): at most one entry for each
  500 ms the main thread stalled. A write that fails stops that poll's
  writing, keeping it and the rest for the next, so a locked folder costs
  one second's wait a poll, not one a stall. The 20-report cap applies
  only to written reports. While older stalls wait to be written, a newer hang
  isn't opened, so no report is written ahead of them and the cap never
  removes it before them; it opens once they're written, from the same
  last beat, so its start and duration are unchanged (rev 4 review F15).
- A hang's final rewrite that waits on the lock keeps that first beat's
  duration (round 2, F7). The panic hook's places are
  remembered per report folder, so a hook installed again with another
  folder writes there (F8).
- The main thread's stack is left out on every platform: taking another
  thread's stack needs a signal handler (not async-signal-safe with
  `Backtrace`) or Mach thread APIs; the spec allows leaving it out.
- Hang reports are rewritten every second while the hang lasts
  (`resumed = false`, duration so far), then with the total once the
  heartbeat beats again (`resumed = true`).
- Copies to share later (outside this task's scope): `rfc3339`/`civil` in
  `crash_report.rs` repeat `crates/fe-workbench/src/agent_audit.rs:223`;
  `tilde` there is like `crates/fe-workbench/src/start_page_model.rs:322`
  and `recent_picker.rs:191` (kiln-core would be the shared home). The
  test's `folder()` is like `kiln/crates/kiln-platform/tests/config.rs:55`'s
  `TempDir`; kiln-platform has no shared test-support module. The
  temporary-file-then-rename write is also in fastedit's
  `write_a11y_dump` (`crates/fastedit/src/main.rs`), which uses one fixed
  name.
- Checked in the app under Xvfb (round 0): no report while it ran normally
  or while no window had focus; with a focused window, each 2 s SIGSTOP
  wrote one `<time>-hang.toml` under `$XDG_STATE_HOME/tenmoku/crashes/`,
  updated to `duration_ms = 2016`, `resumed = true` once it ran again.
