---
task_uid: "01m9cd8xvjk62tcccaj7g2kh7t"
task: "T2456"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-remote-client tests two_remote_hosts_edit_one_document, an_open_over_a_chunk_arrives_whole and presence_reaches_the_other_participant pass (tests/remote_collab.rs: two RemoteHosts over delayed links to one in-process server config)"
    required: true
    manual: false
  - id: "C2"
    text: "fe-remote-client test a_cut_link_ends_and_rejoins_on_the_next_connection passes: A gets Ended(Lost) and B PeerLeft; after Conn::reconnected A gets Rejoined with a new id and B PeerJoined"
    required: true
    manual: false
  - id: "C3"
    text: "fe-remote-client test dropping_the_session_cancels_the_join passes; cargo nextest run -p fe-remote-client passes with the existing remote tests unchanged"
    required: true
    manual: false
---

# fe-remote-client: a remote window's connection joins pairing sessions over channel 6 (RemoteHost as a RoomHost), and joins again on the next connection after a lost link (live pairing 4/8)

# fe-remote-client: RemoteHost is a RoomHost over channel 6, and joins again on the next connection

Live pairing, phase 1, card 4 of 8 (design `live-pairing/design.md` § 2.2).
A remote window's connection can now join a pairing session.
`fe_remote_client::RemoteHost` implements card 02's `fe_collab::RoomHost`
over card 03's channel 6, so the workbench (card 05) uses the same trait in
tests (`LocalRooms` in-process) and for real (`RemoteHost` over ssh).

## What to build

`crates/fe-remote-client/src/remote/collab.rs` (new), declared in
`remote/mod.rs`:

- `impl fe_collab::RoomHost for RemoteHost`. `join` sends `CollabOp::Join` on
  `chan::COLLAB`, waits for the first event (`Joined`), and returns a
  `RoomSession` whose `events` a thread named `remote-collab` feeds from the
  join stream. The thread converts `CollabEvent`s to `RoomEvent`s,
  reassembling `Opened` with its `OpenedText` chunks into one `Opened {
  text: Some(..) }`. Dropping the session cancels the request, as dropping a
  watch does (`remote/watch.rs` `Unwatch`).
- `RoomOps` over the same `Conn`. Each op is one request, ended at once. An
  `open`'s text is uploaded as `FsOp`'s write uploads (`remote/fs.rs`, the
  write path). Reuse its chunking helper, made `pub(super)` if needed. Ops
  run off the UI thread, as every `RemoteHost` call does (module docs, D § 11).
- **A lost link.** The thread delivers `RoomEvent::Ended(EndReason::Lost)`
  and waits for the next connection (`Conn` `run_on` / `reconnected`, as
  `remote/watch.rs` `forward` watches again). It then sends `Join` again and
  delivers a new `RoomEvent::Rejoined { me, peers }`. That's a variant this
  card adds to card 02's enum: the participant id changes, and the workbench
  then reopens its documents with `since` (card 05). Ops called while the
  link is down fail with `LinkError::Lost` and are not queued. The
  workbench's replica keeps its changes and resends after reopening.
- `Cargo.toml` gains fe-collab.

## Reuse

- `remote/watch.rs` (the stream thread, `Wakeup`, cancel on drop, again on
  reconnect), `remote/fs.rs` (`request`, `ended`, upload chunking),
  `remote/wire.rs` (path conversion), `conn.rs` (`run_on`, `Retry`).

## Precedent

T2063 / 990b5d251: a new `remote/pty.rs` over a channel, its `remote/mod.rs`
and `wire.rs` lines, `Cargo.toml`, and `tests/remote_pty.rs` against an
in-process server.

## Tests (new file `crates/fe-remote-client/tests/remote_collab.rs`)

Two `RemoteHost`s over two links (each delayed by `delayed`, as
`tests/remote_watch_search.rs` `serve()` sets it up) to `tenmoku_server::serve`
with clones of one `Config`, so they share its `LocalRooms`:

- `two_remote_hosts_edit_one_document`: both join `/root`, A opens `a.txt`,
  then B opens it and gets A's text. A and B each push one insert at offset
  0 through their replicas. Both texts end equal.
- `an_open_over_a_chunk_arrives_whole`: 300 KiB of text.
- `presence_reaches_the_other_participant`.
- `a_cut_link_ends_and_rejoins_on_the_next_connection`: shutting A's socket
  gives A `Ended(Lost)` and B `PeerLeft`. Handing A's `Conn` a new connection
  (`Conn::reconnected`) gives A `Rejoined` with a new id and B `PeerJoined`.
- `dropping_the_session_cancels_the_join`: B gets `PeerLeft`.

## Implementation notes

- Reused `remote/fs.rs` `request`, `ended` and `upload` (now `pub(super)`,
  taking the chunk's body so `OpenedText` uses it too), `Wakeup`, `wire.rs`'s
  path and stamp conversions, and `Conn::run_on` / `next_unless`.
- Copies to share later: `collab.rs` `Leave` is `remote/watch.rs` `Unwatch`
  (watch.rs is out of scope). `collab.rs`'s changeset, presence and peer
  conversions mirror `tenmoku-server/src/convert.rs`'s the other way round,
  as `wire.rs` does for the other channels.
- `convert.rs` sends `EndReason::Lost` as `Closed` and `Rejoined` as
  `Joined`: only the client makes them.
- A slow reader is held back through the channel's credit until the host's
  room ends it with `FellBehind`, so the room's queue is the only one. While
  it is held, another join on the same connection shares channel 6's window
  and can wait behind it.
- Copy to share later: `tests/remote_collab.rs:31` `serve` repeats
  `tests/remote_watch_search.rs:37` `serve`, taking a `Config` rather than
  `Hosts`. Its shared home is `tests/common/`, and that and the older test are
  out of scope.
- A rejoin the host refuses (a full room) ends the events after `Ended(Lost)`.
- Not handled here: a `Push` is one frame, so one whose changes are over
  `MAX_BODY` (1 MiB), such as a very large paste, fails with an error from
  `push`, though a room shares up to 4 MiB. The workbench (card 05) or the
  protocol needs to cut it up.
