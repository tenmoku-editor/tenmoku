# Port forwarding through the protocol (T440, Mac T2065, remote 10a)

Choices made while cutting D § 8's mechanism
(`docs/decisions/j8wvgszah0-remote-development.md`), in the order a reader
meets them.

## The relay is one type, shared by both ends

`fe_remote_proto::relay` splices a dynamic channel's `Stream` to a
`TcpStream`. The client runs one per accepted connection, the server one per
`Open{Tcp}`, and debug adapters' TCP ports (card 6c, D § 5) can take the
same. It is a new module beside the mux. The one mux addition is
`Stream::stop_signal`, a new type appended to `stream.rs` (the Mac's T2100
is working in `Mux::send_stalls`, which it doesn't touch).

Each direction is a thread. The two share the `Stream` under a mutex that
neither holds while it waits: the sender polls `send_bytes_async` once with
its own waker and lets go, and the receiver does the same with
`poll_recv`. A blocking `send` under the lock would deadlock the two ends
against each other, each sender waiting for credit that only the other
side's (locked-out) receiver returns.

A third thread waits on the stream's `StopSignal` (the route's condvar:
the peer's cancel, the lost link, or the `Stream` dropped, which also
notifies it: round 2, F9) and shuts the socket then. Without it
(review round 1, F1) a relay whose threads were both blocked on the socket
never saw either: a read of an idle connection after a half-close, or a
write to a program that stopped reading. The signal is released when both
directions end, and the socket and stream are dropped then, whoever still
holds the `Relay` handle.

## Close semantics follow TCP, as ssh's do

- A socket's EOF is the channel's `End(Ok)`; the peer's `End(Ok)`
  half-closes the other socket (`shutdown(Write)`). A request–half-close–reply
  exchange crosses intact (`a_half_close_from_the_client_still_lets_the_reply_through`).
- Anything else drops the connection both ways at both ends: a failed read
  or write, a lost link, `Relay::close` (stop, disconnect, window close), or
  a dropped `Stream`. This side cancels the channel; a relay that sees the
  peer's cancel shuts its own socket at once, even while idle, so a dropped
  connection never waits for its program to send something.
- A drop also ends this side's direction `Cancelled`, and wakes a send
  waiting for credit, which gives up (rev 2 review, F9). A cancel says
  nothing once the peer has ended its own direction, so without this a
  stop after the host half-closed, with the host's program reading
  nothing, left the send parked on credit that never came and the host's
  connection open until the link went; so did an error `End` from the
  peer while the send waited. The socket's EOF after a drop is the shut's,
  not the program's, so it ends `Cancelled` too, never `Ok`.
- So "closing either side ends the channel" holds the way it does for
  `ssh -L`: a program that closes makes the other side's program read EOF,
  and the channel ends once that one closes too (servers close on EOF). A
  write into a connection closed at the far end resets it and ends the
  channel then. A cancel or a lost link ends it at once, whatever either
  thread is blocked on (`a_lost_link_after_a_half_close_still_ends_the_connection`,
  `a_lost_link_while_the_local_program_isnt_reading_ends_the_connection`).

## The server opens only loopback addresses

`Open{Tcp{host, port}}` connects only when `host` is a loopback IP literal
(`127.0.0.1`, any of 127/8, `::1`). A name, `localhost` included, or any
other address is refused with `Unsupported`, naming `host:port`. A forward
reaches what listens on the host itself (D § 8 sends `127.0.0.1`, § 5 the
adapter's loopback port), and a session shouldn't be a proxy onto the host's
network or depend on its resolver. This also keeps
`tests/handshake.rs::open_is_refused_with_a_clear_status` (outside this
card's scope) true as written: it opens `localhost:8080`.

The connect runs on a thread of its own, so a slow one holds up no fs, watch
or search request. Each open claims the link's next dynamic channel (a
channel carries one stream for the life of a link, so they aren't reused:
65,472 connections per link, and a reconnect starts again) and marks it bulk
before `Opened` goes, as the client does when it claims it (D § 2.4). 

A cancelled `Open` can't be made safe once its channel is claimed (review
round 2, F8): a `Cancel` that reaches the host after `Opened` is queued
purges that reply unsent and keeps the `End`, so the client never learns
the channel while the host relays it. So **fe-remote-client never cancels
an `Open`**: a stop, disconnect or window close drops the local connection
at once and lets the `Open` run to its end (at most the host's 10 s
connect timeout), and a channel it brings after the stop is claimed and
dropped, which ends the host's connection too
(`stopping_a_forward_drops_a_connection_still_opening` answers the held
`Open` after the stop and sees the channel closed). The server still does
what it can for a client that does cancel: an `Open` cancelled during the
connect gets no channel, and one seen cancelled after its `End` isn't
relayed. A cancel that lands between that look and the writer is the
residue, for such a client only.

## The client's forwards follow the `Conn`

`Forwards::new(conn, remote_ports)` is a window's set. Listeners bind
`127.0.0.1` only, and nothing else is ever bound (round 1, F3: probing
`0.0.0.0`/`[::]` by binding them briefly listened on every address). A
port counts as in use when:

- the bind of `127.0.0.1` is refused. On Linux that covers a program bound
  to `0.0.0.0` or a dual-stack `[::]` too;
- or a connect to `[::1]:<port>` is taken: `localhost` may reach `::1`
  first, and a program bound only there doesn't stop the bind;
- or, off Linux, a connect to `127.0.0.1:<port>` is taken: std's
  `TcpListener::bind` sets `SO_REUSEADDR`, which on macOS lets a loopback
  bind sit beside a wildcard one. A connect probe never listens; its only
  effect is a connection, closed at once, to a program that holds the port
  anyway.

The search runs from the port asked for up to 65535 (round 1, F6: it
stopped after 64), and `Forward::local`/`Forward::moved` report where it
landed ("5173 was in use").

Each accepted connection is registered as opening before its `Open` goes,
and the `Open` is sent under the same lock a stop takes (round 1, F2), so a
stop that comes first sends nothing. A stop, a disconnect or the window's
close drops the opening connections at once; their `Open`s aren't
cancelled (above), and a channel that comes back is claimed and dropped. The opener holds
only the reply, not the `Connection`, while it waits, so a disconnect lets
the link go.

A listener's accept ends without a new descriptor (round 1, F7: a wake-up
connect could fail when out of them): on Linux by shutting the listening
socket through a dup made when it was bound, which ends a blocked accept;
elsewhere the socket is non-blocking and the accept looks every 20 ms (the
crate's `STOP_POLL`), which delays a new connection's accept by at most
that. Either way a stop returns once the port is let go.

`Conn` gained a watch hook (called after `reconnected` and `disconnected`,
with no lock held) and an `Epoch`: the connection's generation, the count
of disconnects, and whether it is disconnected now. Forwards compare the
epoch with the one they last followed, so neither a late nor a merged
notification loses a transition (round 1, F5):

- any disconnect since removes every listener and connection, even when a
  reconnect has followed it by the time they look;
- each new connection forwards the `remote.ports` entries not listening,
  so one that couldn't bind is retried on the next connect, after a
  dropped link as after a disconnect (round 1, F4). What Forward a Port…
  added isn't restored after a disconnect.

A dropped link alone changes nothing else: connections drop with the link,
the listeners stay, and a connection taken while the link is down is closed
(design § 6: "new connections wait or fail").

`PortSpec` parses the two `remote.ports` forms (`3000`, `"5432:15432"`, the
same as fe-config's `PortForward::resolve`). fe-remote-client doesn't depend
on fe-config, and no window connects yet, so reading `remote.ports` into
`Forwards::new` is the connect UI's wiring (phase 5), with the Ports tab's
rows from `Forwards::list`/`unbound`/`connections` (card 10c).
