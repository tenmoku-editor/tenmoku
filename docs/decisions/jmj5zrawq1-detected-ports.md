# Detected ports (T2066, remote 10b)

Choices made while cutting D § 8's "Detected" source
(`docs/decisions/j8wvgszah0-remote-development.md`) and design § 6, and the
two questions this card stopped on.

## The wire: channel 7, the whole set each time

Ports get a fixed service channel, `chan::PORTS = 7`, beside watch's 2:
`PortsOp::Watch` is a request that stays open (D § 2.2's subscription), and
each `Data` is a `Vec<Listening>`, typed in `check_body` as the other fixed
channels' bodies are. Channel 0's `Data` is typed as `Opened`, so a
subscription can't live there, and a dynamic channel from `Open` would have
made the reports opaque bytes.

Each report is the whole set, sorted by port, sent at once and then only
when the look every `PORTS_EVERY` (2 s) finds it changed. A whole set is
small (at most `PORTS_MOST`, 256) and lets a client that loses its link
take the next session's set as it comes, with no deltas to replay. A port
bound to loopback and to every address (IPv4 and IPv6, say) is one entry,
`Bind::Wildcard`.

## The session's process tree

Its roots are the session's programs (`Open{Process}`, the `Table`), the
shells of the resumable ptys the session keeps through its grace (T901),
whichever link opened them, and the shells of its link's ptys, held in
`ports::Roots` while each pty runs; the
tree is every process below them by parent pid. `Daemon::spawn_group`'s
leaders, a test hook, aren't roots. A session with no roots asks the host
nothing.

- **Linux:** `/proc/net/tcp` and `tcp6` give the listening sockets by inode
  (state `0A`, the address words in this machine's byte order); every
  process's parent comes from `/proc/<pid>/stat`, and only the tree's
  processes' `/proc/<pid>/fd` links are read.
- **macOS:** `lsof -nP -iTCP -sTCP:LISTEN -F pcn` (field output, parsed
  rather than columns), and `ps -A -o pid=,ppid=` for the parents, run only
  when lsof found a listener. lsof's exit 1 with no output is "nothing
  listens".

A look that fails ends the request with the host's error.

## The client follows it as it follows a watch

`RemoteHost::listening_ports` is a `Subscription` like `watch`'s, and the
two now share `remote/follow.rs`: send, wait for the first body, feed a
thread until dropped, and send again on the next connection after a lost
link. Watch's first, empty batch is skipped by its decoder, as it was; the
ports' first report is delivered. The fe-remote-client tests' copies of
`served()` became one, `remote::served`.

## The window's side

`remote_ports::RemotePorts` takes the reports (as an async channel, which
`remote_ports::reports` makes from the subscription) and a `Forwarder`
(a window's `Forwards::forward`). A port is offered on its first
appearance only, for the life of the entity. `remote.auto_forward` is read
as each port appears. The forward runs off the UI thread; Open in Browser
then opens `http://localhost:<local>`, the local port the forward got. A
declared port (`RemotePorts::declare`) is forwarded whatever the setting.

## Questions the lead decided (12-12)

Both were split off rather than widened: question 2's wiring is T2490, and
question 1's `ports` key, as proposed below, is T2491 (after T2490). This
card keeps `remote_ports`' `dead_code` allow outside tests until T2490.

1. **C3: no run or task configuration declares a port.** The spec says to
   use an existing field, else ask. `task_defs::Task` has no port field,
   and `launch_defs`' `port` is an attach target (the debugger connects to
   it), not a port the program listens on. The mechanism is in
   (`RemotePorts::declare`, tested by
   `a_declared_port_is_forwarded_when_it_appears_whatever_auto_forward_says`);
   what's missing is the field and the call. Proposed: a `ports = [5173,
   "5432:15432"]` key on tasks-file entries and launch entries (the
   `remote.ports` forms), parsed in `task_defs.rs` / `launch_defs.rs`, and
   the window's `RemotePorts::declare` called when such a task or run
   starts (`task_run.rs`, the run widget's start). That needs those files
   in scope, and the tasks-file reference in docs/user.
2. **Nothing makes a window's `RemotePorts` yet.** A remote window's
   connection lives in `remote_window.rs`'s `RemoteLink`, whose `Conn`
   is private to that file, which is outside this card's scope. The
   wiring is: on `connected`, a `Forwards` over the link's `Conn` (with
   `remote.ports`, which nothing reads yet either, D § 8 / T440's note) and
   a `RemotePorts` over `remote_ports::reports(host.listening_ports())`,
   toasting in the link's first window; both dropped on `disconnected`.
   Until then `remote_ports` carries a `dead_code` allow outside tests.
