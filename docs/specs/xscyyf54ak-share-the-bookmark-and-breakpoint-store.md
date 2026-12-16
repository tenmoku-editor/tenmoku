---
task_uid: "01m9zbnhqbzk29mdxscyyf54ak"
task: "T2525"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "Each copy F4 lists is gone: bookmarks.rs and debug_breakpoints.rs call one shared store-registration, ordered-write and editor hand-off helper, and bookmarks, the terminal panel and the debug commands use one name prompt."
    required: true
    manual: false
  - id: "C2"
    text: "No behaviour change: the existing bookmarks, debug breakpoint, terminal and debug session tests pass unchanged."
    required: true
    manual: false
---

# Share the bookmark and breakpoint store helpers and the name prompt instead of bookmarks.rs's copies (T2521 F4)

Review finding F4 of T2521 (low), carried by lead disposition so the bookmarks chain (T2521, T2522, T2325) can land.

crates/fe-workbench/src/bookmarks.rs copies code that already exists elsewhere. Factor each shared part out and have both users call it (AGENTS.md "Reuse before you write"):
- store registration: bookmarks.rs:70/92 copies debug_breakpoints.rs:81-112;
- ordered writes: bookmarks.rs:432 copies debug_breakpoints.rs:179-203;
- editor hand-off: bookmarks.rs:547/600 copies debug_breakpoints.rs:725-795;
- NamePrompt: bookmarks.rs:857 copies terminal_panel.rs:2948 and debug_session/commands.rs:548.
Line numbers are as of T2521's landing; re-locate them after T2522 and T2325 land. The shared store helpers go next to the line_marks code T2520 extracted, and the name prompt goes in one fe-workbench module both panels use (or kiln-ui if it is a generic text-prompt widget). No behaviour change: the existing bookmarks, breakpoints, terminal and debug tests pass unchanged.

## Implementation notes

- `line_marks/store.rs` holds what both stores share: the per-root registry (`for_root`), the state
  directory override, state file path and read, ordered writes (`Writes`), and the windows' editor
  hand-off (`follow_workbenches`, `Handed`).
- `name_prompt.rs` holds the one-row `NamePrompt<A: Answer>` picker delegate, used by Add Named
  Bookmark…, `terminal.rename` and `debug.start_with_args`. It reuses `Picker` / `PickerDelegate`.
- T2522 F2 (carried): `bookmarks_from_caret` now takes each file's positions from the buffer a jump
  in this window lands in (its own editor's, or a diff view's shared one), else from disk. It feeds
  Next/Previous and the Go to Bookmark… picker. Covered by
  `another_window_goes_to_the_line_in_its_own_buffer`.
- Follow-ups, outside scope: the module doc of `bookmarks_picker.rs:6-11` still says other files'
  lines come from the first open buffer; `git_stash.rs:575` has another one-row prompt that could
  use `NamePrompt`.
