# Terminal

> Status: stub

The integrated terminal: opening it, shells, and working with several sessions.

## Programs that copy

A program in a terminal can put text on your clipboard (the OSC 52 escape
sequence): tmux and vim over ssh use it to copy. Because any output can send
it, including a file you `cat` or a log from a remote host, Tenmoku only lets
the terminal that has keyboard focus do it, drops anything over 100 KiB, and
says "Terminal copied N characters" in the status line when it does.

`terminal.clipboard_write` changes that: `"focused"` (the default), `"always"`
for any terminal, or `"never"`. A project file can't set it, and an agent's
terminal never writes your clipboard.
