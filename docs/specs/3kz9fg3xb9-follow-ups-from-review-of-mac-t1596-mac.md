---
task_uid: "01m969d65ejtc3sm3kz9fg3xb9"
task: "T836"
rev: 3
type: "chore"
complexity: "m"
criteria:
  - id: "C1"
    text: "F1: the suggestion prefix is the exact text between the prompt end (B) and the cursor, trailing spaces kept (also inside quoted arguments) and wide and combining characters intact: after typing `git ` accepting `git status` inserts `status` with no doubled space; tested"
    required: true
    manual: false
  - id: "C2"
    text: "F2/F3: a suggestion shows only when the cursor is at the end of the whole logical command, soft-wrapped continuation rows included, and its prefix can be reconstructed exactly. A multiline command (one with an explicit newline between B and the cursor or after it) never gets a suggestion, because blank cells can't be told from typed spaces. Tests: moving into blank cells before a wrapped continuation shows none; a multiline command with spaces before a newline, and one with a whitespace-only continuation row, show none; Right and End then insert nothing (review qf891d F2, F3)"
    required: true
    manual: false
  - id: "C3"
    text: "F4: the command is captured from B to C when C arrives, kept in memory apart from scrollback, and published to history on completion. Completed records are kept until the history consumer retrieves them, with no count cap that drops unread ones (review qf891d F1). Tests cover output that scrolls the command out of scrollback, cleared scrollback, a partly evicted command starting with a space (still excluded), and a burst of more than 100,000 completions before the first poll, all delivered"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p fe-terminal -p fe-terminal-view passes, as do the fe-workbench terminal_suggestion tests; clippy --all-targets is clean"
    required: true
    manual: false
---

# Follow-ups from review of Mac T1596 (Mac T2370)

Findings of the review of T1596 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-terminal/src/shell.rs:799: Prefix extraction uses text_between(), whose alacritty bounds_to_string() drops trailing blank cells. Typing `git ` therefore matches as `git`, and accepting `git status` inserts ` status`, producing two spaces. Inside quoted arguments this changes command semantics.
  fix: Extract the exact B-to-cursor text, preserving typed spaces and handling wide and combining characters. Add acceptance tests for trailing spaces, including inside quoted arguments.
  instances: crates/fe-terminal/src/shell.rs:799

- F2 medium crates/fe-terminal/src/shell.rs:794: Blank cells after the cursor on its physical row do not establish that the cursor is at the command's end. A wrapped command can continue on the following row while the current row ends in spaces; moving back into those spaces enables a suggestion and makes Right/End insert text into the middle of the command.
  fix: Check the complete logical command, including wrapped continuation rows, and suppress suggestions when the cursor is not demonstrably at its end. Test cursor movement into whitespace before a wrapped continuation.
  instances: crates/fe-terminal/src/shell.rs:794

- F4 medium crates/fe-terminal/src/shell.rs:772: History reads command text from retained terminal cells only after completion. If output scrolls B-to-C text out of scrollback before D arrives, the command is lost; partially retained wrapped commands can instead be recorded as truncated suffixes, potentially losing the leading space that should exclude them.
  fix: Capture the complete B-to-C command when C arrives, retain it in memory independently of scrollback, and publish it to history on completion. Test large output, cleared scrollback, and partially evicted commands starting with a space.
  instances: crates/fe-terminal/src/shell.rs:772, crates/fe-terminal-view/src/view.rs:295

## Known limits

- A cursor moved back with the arrow keys into trailing spaces the user typed on the same row looks the same in the cell grid as a cursor after a readline backspace, which overwrites with blanks. Suggestions stay on after a backspace. So in that rare arrow-key case a suggestion can show, and Right/End would insert at the cursor. Telling the two apart needs shadow input tracking of the keys sent (review 270gy8 F4, lead's call 12-06).

## Implementation notes

- F1/F2: `ShellState::exact_text` (shell.rs) reads cells B..cursor exactly (blanks, wide chars once, combining chars); `typed_command` also returns `None` when the cursor row's last cell has `WRAPLINE`.
- F4: the command is copied into `Block::command` when `C` arrives and `finished_commands` reads that, no longer the grid; a command already partly trimmed from history at `C` is dropped.
- Shared `cell_range` is used by both `text_between` and `exact_text`.
- Finished command lines are kept in `ShellState::published`, outside the pruned blocks, until the view takes them (`finished_commands(after)` forgets what the caller has seen; the view drains it even with suggestions off).
- Multiline commands (F2/F3, rev 2): `Block::furthest` tracks how far the cursor got (the parser is fed line by line while a command line waits); `typed_command` returns `None` when B..furthest holds a line break. No cap on unread published lines.
- Known limit (F4, review 270gy8, lead's call): a cursor moved back with the arrow keys into trailing spaces the user typed on the same row looks the same in the cell grid as a cursor after a readline backspace. Suggestions stay on after a backspace, so in that rare arrow-key case a suggestion can show and Right/End would insert at the cursor. Telling them apart needs shadow input tracking of the keys sent. No code change for it.
