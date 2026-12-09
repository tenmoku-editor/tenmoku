---
task_uid: "01m9945mf71eqyhfmk7m5412sh"
task: "T864"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests/crash_notice.rs: an unseen panic report in a temp state dir gives one toast at launch, 'Tenmoku quit unexpectedly' (or 'stopped responding' for a hang), with Report on GitHub… and Dismiss choices; either choice marks it seen and it isn't offered again"
    required: true
    manual: false
  - id: "C2"
    text: "Report on GitHub… opens the repository's new-issue URL with a title and body built only from values the app's own data proves (version, OS, arch, the message or hang kind, last command ids that command_catalog() registers), cut to fit 8 KB, saying where the full report is; the URL holds no stack frames, no location, no file contents and no home-folder path, tested with a hand-edited report whose frames and location hold identifier-shaped text"
    required: true
    manual: false
  - id: "C3"
    text: "On macOS the body also names the newest Tenmoku .ips in ~/Library/Logs/DiagnosticReports written after the report, for the user to attach (tested with a temp folder)"
    required: true
    manual: false
  - id: "C4"
    text: "Reports over 30 days old aren't offered; the text is in crash.ftl through tr!"
    required: true
    manual: false
---

# "Tenmoku quit unexpectedly" on the next launch: a toast offers to open a prefilled GitHub issue from the saved crash or hang report, naming the macOS .ips to attach; nothing is sent unless the user chooses (T2122 §4) (Mac T2296)

# Crash notice (T2122 §4, part 2)

Parent spec: T2122 §4. It reads the reports the crash capture card writes.
It uses the toast's `Choices`, so focus stays where it is. It sends nothing:
the user's browser opens a prefilled issue, and the user attaches the report
or `.ips` if they want to.

## Lead decision (rev 2): no stack or location in the URL

Review 0khvnc round 2 F1 (high): the report's location and stack frames can only be shape-checked, so a hand-edited
report can put identifier-shaped text (`private_password.rs:1:1`, `private::password`) into the prefilled URL. The
lead's call is option (b): the new-issue URL's title and body carry only what the app's own data proves (version, OS,
arch, the panic message from STD_MESSAGES or the hang kind, and command ids command_catalog() registers). The top of the
stack and the location stay out of the URL; the body says where the full report is (and, on macOS, the .ips) for the
user to attach. Remove the stack/location sanitising code that is no longer needed rather than keep it unused.

## Implementation notes

- `fe_workbench::crash_notice`: `CrashNotice` (the `CrashReports` folder,
  the home folder read `~`, and on macOS
  `~/Library/Logs/DiagnosticReports`; tests pass temp folders through
  `with_home` / `with_diagnostic_reports`) and `offer_crash_report(window,
  notice, cx)`. fastedit makes the notice right after the crash reports'
  folder, before the panic hook is installed, and offers it for the launch's
  first window after `offer_whats_new`, never in a `--wait` or `--perf`
  launch.
- Reused: kiln-platform's `CrashReports::unseen` / `mark_seen` (T807), its
  `STD_MESSAGES` and `WITHHELD`; the toast's `Choices`, pushed onto the
  window's `ToastLayer` as `grammar_prompt::ask_toast` does, with its
  oneshot-answer pattern; `cx.open_url`, which tests read back with
  `opened_url()`; the tests' `support::serially` and `support::window`.
- What's offered (review k1bw7w F2): the newest by the `time` it holds,
  not its name, since a panic raised again rewrites its earlier report with
  the later time; of the unseen reports that were in the folder when the
  notice was made, by path (review vhv8hr F5: a snapshot, not a time cutoff,
  so a report this run writes within the same millisecond, or with an older
  time, isn't offered by this launch), and in the 30 days before the offer,
  by its `time` field, else the file's modified time. One toast, whatever the count. Any answer,
  Report, Dismiss or none (the close button, Escape, Dismiss Notifications,
  the window closing), marks it and the older unseen reports it stands for
  seen: one offer covers them, and the folder holds them all.
- What the URL holds (rev 2, the lead's decision on review 0khvnc F1):
  only what the app's own data proves of the report, else `(unreadable)`:
  the message only when it is exactly one of `STD_MESSAGES` (else
  `WITHHELD`); the version only as numbers, `X.Y.Z` or
  `X.Y.Z-{preview,alpha,beta,rc}.N`; the OS and arch only as one of
  `std::env::consts`' names; a panic's count and a hang's duration, which
  are integers; and the last 20 command ids, each parsed with
  `CommandId::parse` (reused, review 0khvnc F3) and kept only when
  `fe_workbench::command_catalog()` knows it (a plugin's command, which the
  static catalog can't know, is left out). The location and the stack are
  never in it: the body names the full report, which holds them, for the
  user to attach. The round-1 shape checks for locations and frames are
  gone with them. The title and body then read `~` for the home folder.
  The full report is named by its path after marking seen
  (`….seen.toml`). Over 8 KB, the oldest commands go first; if even with
  none it doesn't fit (a very deep state folder), both files to attach are
  named by their file names, whole (review vhv8hr F4), and the commands are
  tried again from all of them. The report's folder, which
  `TENMOKU_STATE_DIR` or `XDG_STATE_HOME` can put anywhere, is then not
  described but shown: Report on GitHub… reveals the report in the OS's
  file manager, and the issue says so (review pmxv59 F4). The `.ips`
  folder is always `~/Library/Logs/DiagnosticReports`, so the text names
  it. The reveal goes through the workbench's `RevealSeam`, else
  `App::reveal_path`, as Reveal in Finder does; `CrashNotice::with_reveal`
  lets the integration test record it (the seam is crate-private).
  Named so the body is bounded (a file name is at most 255 bytes) well
  under 8 KB, so nothing is ever cut mid-text.
- The `.ips`: the newest `Tenmoku-*.ips` modified at or after the report's
  time.
- The issue's title and body prose are in `crash.ftl` with the toast's, so a
  user sees their own language in the page before sending; the report's
  fields (message, ids) stay as written.
- Copies to share later (outside this task's scope): `tilde` here is
  kiln-platform `crash_report.rs:551`'s (private there); the test's
  `rfc3339` repeats `crash_report.rs:626` / `agent_audit.rs:223`; the path
  `tilde`s in `start_page_model.rs:322` and `recent_picker.rs:191` do the
  same for a path. kiln-core would be the shared home. The seam-or-GPUI
  reveal match in `reveal_in_file_manager` is the third copy, after
  `path_commands.rs:123` and `project_panel_os.rs:61`; a `pub(crate) fn
  reveal(path, cx)` in `path_commands.rs` would be its home.
- Review 0khvnc (round 2): F3 and F1 as above. F1's fields that can't be
  proven, the location and frames, were the open question; the lead chose
  to leave them out of the URL (rev 2), tested with a hand-edited report
  whose location and frames hold identifier-shaped text
  (`a_hand_edited_location_and_stack_stay_out`).
