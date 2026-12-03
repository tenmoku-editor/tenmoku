---
task_uid: "01m8vprmh9e121tf3s5b8ypmhr"
task: "T511"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "With the default, an OSC 52 write from a terminal without keyboard focus leaves the clipboard unchanged, and one from the focused terminal sets it and says so in the status line"
    required: true
    manual: false
  - id: "C2"
    text: "A write over 100 KiB is dropped"
    required: true
    manual: false
  - id: "C3"
    text: "terminal.clipboard_write takes focused, always and never, and a project file can't set it"
    required: true
    manual: false
---

# Terminal output can replace the clipboard unseen (OSC 52): write it only from the focused terminal, capped and shown, with a user-only terminal.clipboard_write setting (security review 2 T1)

Security review 2 (2026-12-01), finding T1. Low. The default is the user's call (see "Decision").

## The gap

Any program's output can replace the system clipboard: the terminal honours OSC 52 writes with no condition (`crates/fe-terminal/src/session.rs:343`, `Event::ClipboardStore(_, text) => self.send(TerminalEvent::ClipboardStore(text))`; `crates/fe-terminal-view/src/view.rs:508-510`, `cx.write_to_clipboard(…)`). A `cat` of a file from an untrusted folder, a build log, or a compromised ssh host can plant a command the user later pastes into a shell. There is no setting, no focus check, no size cap and nothing shown. (Clipboard reads are not answered, `session.rs:357-360`, and bracketed paste strips the end marker, `keys.rs:171-178`: both good.)

## Decision (user)

Proposed default: allow the write only from the terminal that has keyboard focus, capped at 100 KiB, and show it in the status line ("Terminal copied N characters"). A setting `terminal.clipboard_write` = `"focused"` (default) | `"always"` | `"never"`, user-only (dropped from project files as `terminal.shell` is). The stricter choice is `"never"` by default, which breaks tmux and vim-over-ssh copy for those who use it.

## The fix

As proposed: the setting in `fe-config` (schema, template, docs), read by `fe-terminal-view`; `view.rs` checks focus and the cap before writing; an agent lane's terminal (not the user's) never writes the clipboard.

## Tests

New file `crates/fe-terminal-view/tests/osc52_write.rs`: an unfocused terminal's OSC 52 leaves the clipboard alone; a focused one's sets it; one over the cap is dropped; `"never"` drops all. New file `crates/fe-config/tests/terminal_clipboard_write_setting.rs`: the default, the three values, and a project file can't set it.


## USER decision (2026-12-02)

OSC 52 clipboard writes are honoured only from the focused terminal (the proposed answer; not always, not never).

## Implementation notes

- Reused/extended: `StatusBar::show_expiring` and `nav::SOURCE_SHOWN` (status line message), the `drop_terminal_shell` project filter and `PROJECT_TERMINAL_SHELL` warning (extended with `clipboard_write`), the settings model's `workspace_allowed`/`applied_project` lists, and `TerminalPanelEvent` for the view-to-workbench message.
- `tests/osc52_write.rs` repeats `style`, `screen`, `wait_for_line` and `settle`, as every file in `crates/fe-terminal-view/tests/` already does (e.g. `keyboard.rs:32`, `:80`, `:89`, `:113`; `primary_selection.rs`, `read_only.rs`, `find.rs`). A shared `tests/common/mod.rs` is outside this task's scope; a follow-up should factor them out of all of those files.
- A panel-level test that changing `terminal.clipboard_write` reaches a hidden panel's running sessions was not added (`set_settings` now applies it directly).
