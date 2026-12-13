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

## Ports a task listens on

In a remote window, a task in `.tenmoku/tasks.toml` can say which ports it
listens on, so each is forwarded to this machine as soon as it appears, with
nothing to click:

```toml
[[task]]
label = "server"
command = "cargo run -p server"
ports = [5173, "5432:15432"]
```

Each entry is written as in
[`remote.ports`](reference/settings.md#remoteports): `5173` for the same port
at both ends, or `"5432:15432"` for the host's port and the local one it is
offered on. If that local port is taken, the next free one is used. These
ports are forwarded even when `remote.auto_forward` is `"off"`, and only this
machine can reach them (they listen on 127.0.0.1). In a local window the key
does nothing.

This lasts while the task runs. When it exits, or its tab closes, its ports
stop being forwarded, unless another running task declares them,
`remote.ports` lists them, you chose **Forward** for them, or
`remote.auto_forward` is `"forward"`.

A `ports` that isn't a list of such entries is reported, and its task is left
out.

A launch configuration can list its ports the same way: see
[Debugging](debugging.md#ports-a-program-listens-on).
