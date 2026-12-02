# The remote tenmoku shim (T2064)

Choices within D § 2.2 and § 6.

- **The request** is `ControlOp::OpenFiles` on channel 0, sent by the server,
  answered with its `End` alone. It carries whole paths, positions, whether
  each path is a folder (only the host can tell) and `wait`. At most 64 are
  unanswered on a link, each of at most 256 files and 64 KiB; the client's
  `accept_cap`, 0 until now, is those 64, so a host can't grow the client's
  memory with it (T2308).
- **The owning window.** Every window on a host shares one session, so the
  session alone doesn't name a window. Each window's pty host adds
  `TENMOKU_REMOTE_WINDOW` to its terminals' environment and the shim sends it
  back. The client takes it as a hint: only windows on the link the request
  came over are ever candidates, so another host can't name one. An unknown
  one falls to the window on the nearest folder above the first file, then to
  any window on the link.
- **The socket** is the link's, not the daemon's, in `<daemon socket>.d/` at
  mode 700, and goes with the link, as its ptys do (T1991 may keep both). It's
  made with the first pty, so a session without terminals has none. A daemon
  clears the folder as it starts.
- **The script** runs `tenmoku-server --open`, so it speaks the exact build's
  protocol whatever else is installed, and is rewritten if a temp cleaner
  takes it.
- **PATH.** The shim is first in the environment the shell starts with. A
  login shell's profile may put folders before it (macOS's `path_helper`
  does), and a `tenmoku` in one of those then runs instead.
- **`--wait`** is answered once none of the files has a tab in any window on
  that host, by its path or by another path the host resolves to the same
  file. The host is asked only when no tab has the path itself, and again only
  when the host's tabs change, as a pane changes with every key. A file that
  fails to open holds no wait. Closing the host's last window answers every
  request before the link goes, landed or not, whatever the host still owes.
- **`FsOp::Identity`** has the host resolve a path as a save there would,
  dangling symlinks included; `FsHost::canonicalize` can't. It's asked for on
  the connection and awaited, so a slow host holds no thread, and a request
  holds its connection weakly, or a wait would keep the link from going.
- **An interrupted command**, or one whose link is lost, is forgotten whatever
  it's waiting for, files still opening included: what has opened stays, what
  is opening lands, and the rest isn't opened.
- **Socket length.** `Paths` counts a terminal's socket too, and falls back to
  `/tmp` if it doesn't fit. In a build's own cache folder the shim's folder is
  `d`, so its sockets are shorter than the daemon's there.
- Until T2260 a remote window's tabs read this machine's files at the host's
  paths, and so do the tabs this opens.
- **F5 of T2063.** The pty pump now stops on `Stream::hang_up_signal`, which
  the peer's `End` sets even behind unread data, so a full input can't hide it.
