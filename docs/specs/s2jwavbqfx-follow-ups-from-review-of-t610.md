---
task_uid: "01m8ekcq8xa7gjpcs2jwavbqfx"
task: "T761"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T610

Findings of the review of T610 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-terminal/src/shell.rs:1028: Reflow corrupts endpoints that fall exactly at the new width. For example, output containing 20 ASCII characters followed immediately by D on a 40-column grid has offset 20. Resizing to 20 columns clamps its endpoint onto the output row but sets column to zero, so end_row moves before the output and command_output becomes empty.
  fix: Preserve the exclusive endpoint after the last cell when an offset reaches the logical line's boundary, instead of combining a clamped row with column zero. Add regression coverage for completed output resized to an exact width, including a hidden primary grid.
  instances: crates/fe-terminal/src/shell.rs:1028

- F2 medium crates/fe-terminal/src/shell.rs:584: cursor() ignores alacritty's input_needs_wrap state. After printing the last column, the cursor still points at that occupied cell; recording it as an exclusive boundary makes command_output omit the final character when D arrives there. A B after a full-width prompt similarly makes command_text include the prompt's last character.
  fix: Represent the logical boundary after a pending wrap and handle that representation consistently during extraction and anchoring. Test full-width output without a trailing newline and a full-width prompt followed by B.
  instances: crates/fe-terminal/src/shell.rs:584

- F3 medium crates/fe-terminal/src/shell.rs:951: The reflow anchors assume every wrapped row contributes exactly columns content cells. Alacritty inserts or removes LEADING_WIDE_CHAR_SPACER cells when wide characters cross a boundary, so that offset is not stable. For example, narrowing output 'abcd界xy' from 40 to 5 columns places its endpoint one cell early and drops 'y' from command_output.
  fix: Compute and restore logical offsets using the actual cells, accounting for inserted wide-character padding. Add command and output extraction tests across narrowing and widening with wide characters.
  instances: crates/fe-terminal/src/shell.rs:951, crates/fe-terminal/src/shell.rs:1028

- F4 medium crates/fe-terminal/src/shell.rs:668: A D received on the alternate screen still sets finished and exit_code on the newest primary-screen block, although A/B/C there are ignored. A nested shell in an alternate-screen program can therefore finish the outer command prematurely; its real D is subsequently ignored because finished is already set.
  fix: Ignore alternate-screen D events for primary-screen block bookkeeping. Add a test that sends A/B/C/D on the alternate screen while a primary block runs, then verifies that only its later primary-screen D finishes it.
  instances: crates/fe-terminal/src/shell.rs:668

## Implementation notes

- F1, F3: a reflow anchor is now the number of text cells before a boundary in
  its logical line. `GridTap` already counted these, so its code in
  `pty_loop.rs` is factored into `cells_before` and `after_cells`, which both
  use. `shell.rs`'s copy of `logical_starts` is gone: it uses `pty_loop.rs`'s.
- F2: a mark made with a wrap pending has a column equal to the grid's width
  (`Spot::next_cell`). Prompt marks use the same row as the block's
  `prompt_row`. `typed_command` still returns `None` with the wrap pending, as
  the view draws its suggestion on the cursor's cell. With autowrap off, marks
  are placed as before.
- `bounds_to_string` (alacritty_terminal 0.26) adds a char from another row
  when it ends on a leading wide-char spacer, so `text_between` stops before
  one.
- F4: only block bookkeeping ignores a `D` on the alternate screen.
  `CommandStatus` (the tab's spinner and red mark) still follows `C` and `D`
  there, as before.
- Unchanged: a resize still moves a prompt mark to the first row of its logical
  line, which for a prompt after unterminated output is above the block's
  `prompt_row`.
