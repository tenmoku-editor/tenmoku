---
task_uid: "01m9cd8wjcdyx0gqkvd9j9wmsn"
task: "T2455"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-remote-proto tests in tests/collab_bodies.rs pass: every CollabOp and CollabEvent round-trips through postcard, and a full OpenedText chunk fits one frame"
    required: true
    manual: false
  - id: "C2"
    text: "tenmoku-server tests two_links_join_one_room_and_see_each_other, a_push_is_acked_to_its_sender_and_changed_for_the_other and open_uploads_text_in_chunks pass (tests/collab_service.rs, two links served with one Config)"
    required: true
    manual: false
  - id: "C3"
    text: "tenmoku-server tests a_dropped_link_leaves_the_room, ops_for_another_links_participant_are_refused and a_link_that_stops_reading_is_ended_and_the_room_keeps_going pass"
    required: true
    manual: false
  - id: "C4"
    text: "cargo nextest run -p tenmoku-server -p fe-remote-proto passes with the existing service tests unchanged; scripts/check-no-gpui.sh prints ok: tenmoku-server"
    required: true
    manual: false
---

# Protocol channel 6 and tenmoku-server's collab service: two clients' sessions on one daemon join one pairing room per folder and exchange edits, presence and saves in order (live pairing 3/8)

# Protocol channel 6 and tenmoku-server's collab service: a daemon's sessions meet in one room per folder

Live pairing, phase 1, card 3 of 8 (design `live-pairing/design.md` § 2.2
and § 2.4). This card puts card 02's rooms on the wire. fe-remote-proto
gains fixed channel 6, `COLLAB`, and its bodies. tenmoku-server serves it
from one `LocalRooms` per daemon, so two clients' sessions on the same
daemon (the same host user and build) that join the same folder meet. The
client side is card 04.

## Protocol (`crates/fe-remote-proto/src/collab.rs`, new)

- `pub const COLLAB: u16 = 6;` in `lib.rs`'s `chan` module. Its doc comment
  says what it carries. 4 (GIT) and 5 (PROCESS) stay reserved.
- `CollabOp`, the `Request` bodies on channel 6:
  - `Join { root: PathBytes, name: String }`: stays open. Each `Data` on it is
    a `CollabEvent`. `Cancel`, or the link going, leaves.
  - `Open { me: u64, path: PathBytes, since: Option<u64>, len: u64 }`: the
    text follows as upload `Data` chunks, as `FsOp`'s write uploads its bytes
    (`crates/tenmoku-server/src/services/fs.rs` `uploads`, and
    `crates/fe-remote-proto/src/fs.rs`). Copy that framing; don't invent a
    second one.
  - `Close { me, path }`.
  - `Push { me, path, base: u64, changes: Vec<WireChange>, selection: Option<WirePresence> }`.
  - `Presence { me, presence: WirePresence }`.
  - `Saved { me, path, rev, stamp: DiskStamp }`, using the proto's existing
    `DiskStamp`.

  All but `Join` end at once with `End(Ok)`, or with an error for an unknown
  `me`, or one that isn't this link's. Everything else comes back on the join
  stream.
- `CollabEvent`: the wire form of card 02's `RoomEvent`. `Opened`'s text is
  sent as `OpenedText(chunk)` events after it, each at most a `CHUNK`.
- `WireChange { edits: Vec<(u64, u64, String)> }` and `WirePresence`: plain
  serde types. Paths are `PathBytes` (D § 2.1, "Paths on the wire are
  bytes").

## Server

- `Config` (`crates/tenmoku-server/src/lib.rs`) gains `rooms: Arc<dyn fe_collab::RoomHost>`.
  `Config::default()` makes a fresh `LocalRooms`. A daemon has one `Config`,
  so it has one `LocalRooms` across all its sessions. Tests that run two
  `serve`s with clones of one config share a room the same way.
- `crates/tenmoku-server/src/services/collab.rs` (new), dispatched from
  `Services::serve` (`services/mod.rs:63`) for `chan::COLLAB`, as watch and
  search are.
  - `Join` runs on a thread of its own (`on_a_thread`) and forwards the room
    session's events to the stream until it's cancelled or the link goes.
    Then it drops the session, which leaves the room.
  - The other ops look up `me` among the sessions this link joined. A link
    can't act for another link's participant, so the table is per
    `Services`.
  - Bodies are converted to and from fe-collab's types in `convert.rs` (the
    existing conversions file).
- The service sends on the join stream with `Stream::send`, which waits for
  credit. That wait happens on the join's own thread, never under the room's
  lock. `LocalRooms` queues per participant (card 02), so a client that stops
  reading stalls only its own stream, and is then ended with `FellBehind`.
- `Cargo.toml` gains `fe-collab`. `scripts/check-no-gpui.sh` must still print
  `ok: tenmoku-server`. The musl static build isn't affected: fe-collab pulls
  only fe-buffer, fe-text and fe-host, which are GPUI-free.

## Reuse

- `services/mod.rs` `on_a_thread`, `io_failure`, `absolute`.
- `services/fs.rs`'s upload framing for `Open`'s text.
- `convert.rs`.
- The test harness: `tenmoku_server::serve` over `socket_link` pairs, as
  `crates/fe-remote-client/tests/remote_watch_search.rs` `serve()` does, and
  `tests/common` for the raw-frame peer.

## Precedent

T2063 / 990b5d251 (a new body module, `lib.rs` re-exports, a server service
and its `tests/*_service.rs`) and T2064 / 86d8ae7af (a server-side feature
touching `server.rs`, `lib.rs` and `services/fs.rs`).

## Tests (new files)

- `crates/fe-remote-proto/tests/collab_bodies.rs`: every `CollabOp` and
  `CollabEvent` round-trips through postcard (as `tests/body_roundtrip.rs`
  does for the others), and a 64 KiB `OpenedText` fits a frame.
- `crates/tenmoku-server/tests/collab_service.rs`, two links served with one
  config, as two clients of one daemon:
  - `two_links_join_one_room_and_see_each_other`: the second's `Joined` lists
    the first, and the first gets `PeerJoined`.
  - `a_push_is_acked_to_its_sender_and_changed_for_the_other`, in order on
    each join stream.
  - `open_uploads_text_in_chunks`: a 200 KiB file opened by A arrives at B as
    `Opened` plus `OpenedText` chunks equal to A's bytes.
  - `a_dropped_link_leaves_the_room`: cutting A's link sends B `PeerLeft`.
  - `ops_for_another_links_participant_are_refused`.
  - `a_link_that_stops_reading_is_ended_and_the_room_keeps_going`, with the
    limit lowered through the config.
- `cargo nextest run -p tenmoku-server -p fe-remote-proto` passes with the
  existing service tests unchanged.

## Implementation notes

- **Added to scope in rev 2:** `crates/fe-remote-proto/src/frame.rs`. `check_body`
  refuses a `Request` or `Data` on any fixed channel it doesn't list
  (`(Kind::Request, _) => BadChannel`), and the mux calls it on every frame, so
  without two added arms (`chan::COLLAB` → `CollabOp` / `CollabEvent`) a `Join`
  loses the link. Also `crates/tenmoku-server/src/services/fs.rs`, for the
  upload reuse below.
- **Upload framing reused, not copied:** fs.rs's private `upload` and `Failed`
  moved to `services/mod.rs` as `upload::<B>(stream, len, bytes_of)`, generic
  over the channel's `Data` type; fs passes `FsData::Bytes`, collab
  `CollabEvent::OpenedText`. fs.rs's end-status mapping moved there too, as
  `end_with`, which `Open` shares. `Open`'s text is `len` bytes of
  `OpenedText` chunks after the request, as `WriteAtomic`'s are `FsData::Bytes`:
  channel 6's one `Data` type serves both directions, as `FsData` does on
  channel 1.
- **Reused:** `on_a_thread`, `io_failure`, `absolute`, `convert.rs`
  (`stamp`, `host_stamp`, `bytes`, `path`), `pump`/`Mailbox` (the join stream's
  forwarder and cancel wake-up, as watch uses them), `Pool` (one worker: the
  link's ops queue), and the tests' `common::handshake`/`client_config`.
- **Wire choices:** `CollabEvent::Joined` carries `me`, the id the client's ops
  name (a `RoomSession`'s `me`). `Opened`'s `text` is `len: Option<u64>`, the
  text following as `OpenedText` chunks cut at `CHUNK` bytes, even inside a
  char. An `Open` over `MAX_TEXT` is refused before its text is read, and one
  whose text isn't UTF-8 or holds a `\r` ends `InvalidData`.
- **Ordering:** a link's ops other than `Join` apply one at a time in the order
  they came, on a one-worker `Pool`. An `Open` reads its text on a thread of
  its own (so it never sits unread holding the channel's credit) while its
  slot in that queue waits for it, so a `Close` sent after an `Open` can't
  overtake it. An `Open` refused before its text is all in (an unknown
  participant, a bad path, a malformed chunk) ends on its upload thread at
  once, giving back the credit of the text still coming; its queue slot then
  finds nothing to apply. Each queued op checks `go_on` (fs.rs's, moved to
  `services/mod.rs`) at its turn, so one cancelled while it waited never
  applies, and ends through `end_with`.
- **Frame limits (round 1 F1):** `MAX_NAME` (256), `MAX_PATH` (4096) and
  `MAX_SELECTIONS` (1024) in fe-remote-proto bound one peer well under a
  frame (`the_largest_peer_fits_one_frame`); the service refuses an op over
  them with `InvalidInput`. What a room can still make too big for one frame,
  a `Joined`'s peer list or a `Changed` whose edits grew transforming past
  concurrent typing, goes as `Joined`/`Changed` with a `more` count, then that
  many `MorePeers`/`MoreEdits`. Their batching shares `services/mod.rs`'s
  `batched`, the loop `send_batched` now calls.
- **Carried T2064 F7:** fs.rs's `identity` now uses `fe_host::LocalFs::save_target`
  for the symlink walk, keeping the host's canonicalization of the target or,
  when it dangles, of its folder.
- **Copy:** `tests/collab_bodies.rs`'s `round_trip`, `path`, `text` and `stamp`
  are cut-down copies of `tests/body_roundtrip.rs:22`, `:44`, `:48`, `:74`;
  fe-remote-proto's integration tests have no shared support module, and
  body_roundtrip.rs is outside this task's scope. The copy keeps the original's
  reader-decoding check. Follow-up: move them into a shared `tests/support`
  module that both suites use.
