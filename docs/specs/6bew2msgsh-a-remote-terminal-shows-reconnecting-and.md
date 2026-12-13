---
task_uid: "01m9fw5wvsnzjv3a6bew2msgsh"
task: "T903"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-terminal's StreamPty turns R9's notices into TerminalEvents; the view shows Reconnecting… over the terminal and sends no typed input while reconnecting (tests/remote_reconnect.rs with a fake PtyControl)"
    required: true
    manual: false
  - id: "C2"
    text: "On Gap the terminal resets its emulator (alacritty Term reset, scrollback kept), prints the dim line 'Output was lost while disconnected', then resizes to its current size so the host redraws; the test checks all three"
    required: true
    manual: false
  - id: "C3"
    text: "Without a gap no reset happens: the grid after resume equals an uncut run's"
    required: true
    manual: false
  - id: "C4"
    text: "The strings are in terminal.ftl, passed in by terminal_panel.rs"
    required: true
    manual: false
---

# A remote terminal shows Reconnecting… and takes no input while its link is down, and after lost output resets with a dim line and a redraw (remote phase 9, D § 7, § 11) (Mac T2338)

# A remote terminal shows Reconnecting… and takes no input while its link is down, and after lost output resets with a dim line and a redraw (remote phase 9, D § 7, § 11)

Split from T1991 (rev 4), part 10. D § 7 Overflow, *pty*, and D § 11's Terminal row: "Tab shows 'Reconnecting…' and takes no input; on resume the stream continues from the last acknowledged byte, or resets with a 'lost output' line and a redraw".

fe-terminal-view has no catalogue: its strings come from fe-workbench (terminal.ftl through terminal_panel.rs), as T2063's did. T1813 (ready) also edits terminal_panel.rs.

## Working rules (every T1991 child)

- Design: `docs/decisions/j8wvgszah0-remote-development.md` (D below). The parent's carried findings' details: `docs/decisions/003jbfnfs2-review-r1-scope.md`.
- Survey before coding: trace every path a criterion claims down to the call that does the I/O. The false-pass trap from T2055 (`docs/decisions/003jbfnfs2-remote-window-scope.md`): an in-process server serving `Hosts::local()` serves this machine's files, so a local path can look like it works remotely.
- If the change needs a file outside the scope, stop and ask the lead for a respec; don't route around it. Notes go in `docs/decisions/<lane>-*.md`.
- GPUI tests connect before a window opens (`tests::remote_window::connect_remote`): background work runs on the test thread, so a window waiting on a connect stalls it.
- Linux-OK. Part of T1991, which must land before any release that ships remote windows.

## Implementation notes

- **In step with the output.** `PtyControl::watch_link`'s closure sends the
  pty loop `Msg::Gap` and waits for the loop to drop its `done` sender. The
  loop first reads what came before the gap, so nothing from before it lands
  after the reset.
- **The reset** is `PtyLoop::lose_output`: out of the alternate screen, the
  screen scrolled into history (`ED 2`), then alacritty's `reset_state` on a
  stand-in grid so the history survives. The parser and shell scanner start
  over, as a sequence may be cut in two.
- **Consequence of the reset** (as specified): a full-screen program that runs
  on redraws into the primary screen, with its modes (bracketed paste, mouse
  reporting) off until it sets them again.
- **No input while down:** the view drops typing, pastes and composed text;
  `Terminal::input_in_place` drops mouse and focus reports, so `mouse.rs` is
  untouched. `Terminal::input` still takes the owner's own `queue_input`,
  which the client holds for the link's return.
- **Down at once** (review F1): `PtyControl::watch_link_now`, told by the
  remote client's channel thread, stops input and shows the banner while the
  writer is still behind; `watch_link`'s ordered notices stay for the gap.
- **Full scrollback** (F3, F6, F7): `ShellState::keeping_history` lets a full
  history hold up to a screen past its limit after a gap, going back as output
  next scrolls a row in. It never evicts older history: where gaps follow one
  another with nothing scrolled between, the screen's last rows that don't fit
  are dropped instead.
- **Before the watches** (F4, F5): the remote writer holds a notice, and the
  output after it, until `watch_link` is registered or the pty is hung up;
  `watch_link_now` is told of an earlier loss even once the link is back.
- **Which notice says the link is down** (F8): once `watch_link_now` has said
  anything, it alone does; `watch_link`'s later ones only place a gap and say
  the pty ended.
- **Sizes** (F9): the loop reads the size as it takes a gap, so a resize sent
  before it isn't undone. The spare rows go back one for each row scrolled in
  (F7).
- **Typed while opening** (F5): dropped if the link was lost meanwhile
  (`Terminal::link_was_lost`); the owner's `queue_input` is kept.
- **The line is set with the spawn** (F2): `Terminal::spawn_on_saying`.
- **Strings** reach the view as closures (`TerminalView::set_link_labels`), so
  they follow the locale.
- **Reuse:** the loop's `Feeder`, `end_sync` and `vi::keep_in_view`; the
  remote client's own resize on a gap is left as it is (the terminal's asks
  for the same size). `fe-terminal` now re-exports fe-host's pty stream types
  beside `PtyHost`, for the test.
