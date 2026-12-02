---
task_uid: "01m8tadzey9d801jp10m3v1317"
task: "T791"
rev: 1
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "F7, detection: with the terminal moved to the sidebar, a session asked for while detection runs is dropped as soon as the sidebar hides or shows another tool window in the terminal's place, so none starts when the terminal is shown again and detection lands after; every sidebar visibility or selection transition cancels (TerminalPanel::cancel_waiting), as the bottom dock's observer does (tests::terminal_profiles::sidebar::showing_another_tool_in_the_sidebar_drops_the_session_waiting_for_detection)"
    required: true
    manual: false
  - id: "C2"
    text: "F7, folder look: a profile's own-folder look that completes while the terminal doesn't show, in the sidebar or the bottom panel, starts no session: the completion checks that the terminal shows, not only the asked counter (tests::terminal_profiles::sidebar::a_folder_look_landing_after_the_sidebar_switched_away_starts_nothing, plus a bottom-panel case)"
    required: true
    manual: false
  - id: "C3"
    text: "F11: no executor worker waits on the folder look: the blocking is_dir stays on a thread of its own, its answer is awaited through a channel and FILE_TIMEOUT is an executor timer (or equivalent async race), so terminal_panel.rs no longer background_spawns profiles::is_dir_within; an fe-terminal test shows a look that hasn't answered leaves the future pending without blocking the polling thread and gives false once the timeout passes"
    required: true
    manual: false
  - id: "C4"
    text: "One bounded-look helper: the async look extends profiles::within (crates/fe-terminal/src/profiles.rs:594) or reuses external_format::on_own_thread (crates/fe-workbench/src/external_format.rs:448) rather than adding a third own-thread helper; is_dir_within and Profile::options keep their behaviour for existing callers"
    required: true
    manual: false
  - id: "C5"
    text: "docs/decisions/7csjgt8ynm-terminal-profiles.md's 'A waiting session belongs to the shown terminal' and 'Resolving to a session' bullets say how sidebar transitions cancel and that the look is awaited without a worker"
    required: true
    manual: false
  - id: "C6"
    text: "The existing tests::terminal_profiles, terminal_tabs_tests, tests::tool_window_placement and fe-terminal tests/profiles.rs suites pass on Linux"
    required: true
    manual: false
---

# Follow-ups from review of T696: the sidebar showing another tool drops terminal sessions waiting for detection or a profile's folder, and that folder's look is awaited without holding an executor worker

Findings of review tmmtjn (round 2) of T696 that don't block the merge (below merge.block_severity), carried when T696 landed as 896461686. Line numbers are on main at 12fd6403d.

- F7 medium crates/fe-workbench/src/workbench_chrome.rs:230: Cancellation observes the bottom dock and the explicit sidebar hide helper, but does not observe the sidebar dock when another tool replaces the terminal. A pending detection request can therefore survive hiding and start after the terminal is shown again; a pending cwd lookup can even start while the terminal is hidden because its completion does not check visibility.
  fix: Cancel pending terminal requests on every sidebar visibility or selection transition, and cover switching away and back while detection or cwd resolution is pending.
  on main: follow_terminal's `shown` observer (workbench_chrome.rs:230-236) watches only the bottom dock it is given (workbench.rs:594); the sidebar's only cancel is hide_sidebar_tool (workbench_chrome.rs:312, drop at :321); the sidebar dock's observer (workbench.rs:825) settles placements and layout keys only; drop_hidden_terminal_requests is workbench_chrome.rs:339 and tool_shown :303. The look's completion (terminal_panel.rs:850-862) checks only `asked`.
  The decision doc already promises this ("Hiding the terminal (any way a tool window hides ...)", docs/decisions/7csjgt8ynm-terminal-profiles.md:94), so the code is what's wrong.

- F11 medium crates/fe-workbench/src/terminal_panel.rs:844: The cwd probe runs on a dedicated thread, but its caller waits synchronously for up to one second inside a background executor worker. Several terminal requests for stalled folders can occupy executor workers and delay unrelated background work, contrary to the requirement that probes not block executor workers.
  fix: Await the bounded probe result asynchronously, with the timeout and blocking filesystem operation handled outside executor workers.
  on main: terminal_panel.rs:846-848 background_spawns profiles::is_dir_within (crates/fe-terminal/src/profiles.rs:586), whose `within` (:594) blocks in recv_timeout (:603). fe-terminal already depends on async-channel.

Regression tests go in a new submodule of the existing tests::terminal_profiles module (`mod sidebar;` in crates/fe-workbench/src/tests/terminal_profiles.rs, file crates/fe-workbench/src/tests/terminal_profiles/sidebar.rs), written against base APIs: the parent's undetected/opened/run_with/started/all_found helpers and the dock.move_tool_window_to_sidebar command (see tests::tool_window_placement). Both must fail at base: the detection one by switching the sidebar away and back before detection lands, the folder one by switching away while the look is pending.

## Implementation notes

- Extended `profiles::within` (fe-terminal): shared `on_look_thread`, plus async `look_before`/`is_dir_before` raced against an executor timer; `is_dir_within` and `Profile::options` unchanged. No third own-thread helper.
- Sidebar dock observer in workbench.rs calls the existing `drop_hidden_terminal_requests`; the look's completion checks `TerminalPanel::shown` (set by `follow_terminal` from `tool_shown`).
- Tests: the parent module's `draw`/`toggle` now wait for the folder look's real-thread answer (`allow_parking` in `undetected`).
