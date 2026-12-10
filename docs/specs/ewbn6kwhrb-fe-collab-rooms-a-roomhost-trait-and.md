---
task_uid: "01m9cd8vje5gcvedewbn6kwhrb"
task: "T2454"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-collab tests two_participants_share_a_document, colours_are_the_lowest_free_index and presence_is_mapped_to_the_current_revision pass (tests/rooms.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "fe-collab tests a_reopen_with_since_catches_up_with_changed_events, leaving_drops_documents_nobody_has_open_and_notifies_peer_left and paths_outside_the_root_and_large_texts_are_dropped pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-collab test a_participant_that_falls_behind_is_ended_and_the_room_keeps_going passes: with the queue limit lowered, a participant that never drains gets Ended(FellBehind) and the others keep receiving events without the room's lock waiting on it"
    required: true
    manual: false
  - id: "C4"
    text: "fe-collab test concurrent_pushes_from_three_participants_converge passes: three threads push random edits through their replicas and every text matches at quiescence"
    required: true
    manual: false
---

# fe-collab rooms: a RoomHost trait and LocalRooms, where participants on one folder share documents, presence and saves over one ordered event stream each (live pairing 2/8)

# fe-collab rooms: RoomHost and LocalRooms (participants, shared documents, presence, saves)

Live pairing, phase 1, card 2 of 8 (design `live-pairing/design.md` § 2.3
and § 2.4). This card adds the room: who is in a pairing session on a
folder, which documents they share, and the events each participant
receives. It's a trait, `RoomHost`, with an in-process impl, `LocalRooms`,
built on card 01's `Authority`. The server (card 03) wraps `LocalRooms` and
the client (card 04) implements `RoomHost` over the protocol, exactly as
`WatchHost` has `LocalWatch` on the host and `RemoteHost` on the client.
Nothing calls it yet, so it lands with no visible change.

## Shape

`crates/fe-collab/src/room.rs`:

```rust
pub type PeerId = u64;

pub trait RoomHost: Send + Sync {
    /// Joins the pairing session on `root` (absolute, on the host) as `name`.
    /// The first event is `Joined`. Dropping the session leaves.
    fn join(&self, root: &Path, name: &str) -> io::Result<RoomSession>;
}

pub struct RoomSession {
    pub me: PeerId,
    pub events: fe_host::Subscription<RoomEvent>,
    pub ops: Arc<dyn RoomOps>,
}

pub trait RoomOps: Send + Sync {
    fn open(&self, path: &Path, text: &Text, since: Option<u64>) -> io::Result<()>;
    fn close(&self, path: &Path) -> io::Result<()>;
    fn push(&self, path: &Path, base: u64, changes: Vec<ChangeSet>, selection: Option<Presence>) -> io::Result<()>;
    fn presence(&self, presence: Presence) -> io::Result<()>;
    fn saved(&self, path: &Path, rev: u64, stamp: fe_host::DiskStamp) -> io::Result<()>;
}
```

(Adjust names to taste, but keep the split: one ordered event stream per
participant, fire-and-forget requests.)

- `Peer { id, name, color: u8, presence: Option<Presence> }`. `color` is the
  lowest index no current participant holds, so the first joiner is 0, and a
  free index is reused.
- `Presence { path, rev, selections: Vec<(usize, usize)>, line: u32, top_line: f32, active: bool }`.
  Selections are anchor and head offsets at `rev`, primary first. `line` is
  the primary head's 1-based line, a hint for anyone without the file open.
  `top_line` is the editor's `top_buffer_line`. `active` says the editor has
  focus.
- `RoomEvent`:
  - `Joined { peers }`: the others, with their last presence.
  - `PeerJoined(Peer)`, `PeerLeft(PeerId)`.
  - `Opened { path, rev, text: Option<Text> }`. `None` means the text you
    sent started the document, or (with `since`) that you're caught up and
    the missed changes follow as `Changed`. `Some` is the room's text, which
    replaces yours.
  - `Changed { path, rev, by, changes, check }`, `Acked { path, rev, check }`.
  - `Presence { peer, presence }`.
  - `Saved { path, rev, by, stamp }`.
  - `Dropped { path, reason: Stale | TooLarge | NotUnderRoot }`.
  - `Ended(EndReason::FellBehind | Closed)`.

Every event for a participant goes down its own `events`, in the order the
room produced it. That ordering is what card 01's `Replica` depends on
(design § 2.1, "Ordering on the wire"). Reuse `fe_host::Subscription`
(`crates/fe-host/src/stream.rs:242`) for it, as `WatchHost` does. fe-collab
gains the fe-host dependency here. fe-buffer already re-exports
`DiskStamp` from fe-host.

## `LocalRooms` (`crates/fe-collab/src/local.rs`)

One per daemon, `Send + Sync`, `Arc`-shared. Rooms are keyed by root path.

- **join**: makes the room if there is none. The joiner gets `Joined`, and
  everyone else gets `PeerJoined`.
- **open**: the path must be under the room's root (`Dropped
  NotUnderRoot` otherwise), and at most 4 MiB (`Dropped TooLarge`).
  - No document yet: an `Authority` is made from the text, and the opener
    gets `Opened { rev: 0, text: None }`.
  - A document exists and `since` is `None`: `Opened { rev, text: Some(room's) }`.
  - `since: Some(r)` and the authority still holds `r`: `Opened { rev: r, text: None }`,
    then each missed change as `Changed`.
  - `since: Some(r)` and the authority doesn't hold `r`: as `None`, the full
    text.
  - A participant with the document open is subscribed to its `Changed` and
    `Saved` events.
- **push**: `Authority::receive`. The pusher gets one `Acked` per applied
  revision. Every other participant with the document open gets `Changed`,
  carrying `by` and `check`. `selection`, if given, is stored as the pusher's
  presence at the new revision and fanned out. `Stale` gets `Dropped Stale`
  for the pusher only.
- **presence**: maps the offsets from `rev` to the document's current
  revision (`Authority::map_offset_since`) when the document is open in the
  room, stores the result, and sends it to every other participant. A path
  with no document is passed through unmapped.
- **saved**: sends `Saved` to everyone else with the document open.
- **close**, and leaving: a document no participant has open is dropped. A
  room with no participants is dropped.
- **Backpressure**: events are queued per participant, never blocking the
  room's lock. A participant whose queue holds more than 8 MiB of event
  bodies (counted approximately as inserted text plus a fixed per-event
  cost) gets `Ended(FellBehind)` and is removed, as if it left. The limit is
  a field so tests can lower it.
- Changesets over 48 KiB of inserted text are split (`ChangeSet::split`)
  before they are queued, so each event fits a protocol chunk.

## Reuse

- Card 01's `Authority`, `ChangeSet`, `transform`.
- `fe_host::Subscription` and `DiskStamp`.
- The local-impl-of-a-host-trait pattern of T724 (472f323de):
  `fe_project::LocalWatch` implementing `fe_host::WatchHost`.

## Precedent

T724 / 472f323de: a trait plus its local impl, plain data types, and tests
of the local impl in its crate's `tests/`.

## Tests (new file `crates/fe-collab/tests/rooms.rs`)

- `two_participants_share_a_document`: A opens `a.txt` with "hello". B opens
  it and gets the room's text. A pushes an insert. A gets `Acked`, and B gets
  `Changed` by A. B's replica, applying it, holds A's text.
- `colours_are_the_lowest_free_index`: A=0 and B=1. B leaves, C joins as 1.
- `presence_is_mapped_to_the_current_revision`: B's presence at revision 3,
  then A inserts 5 bytes before it. A late joiner D's `Joined` shows B's
  offsets moved by 5.
- `a_reopen_with_since_catches_up_with_changed_events`, plus the fallback to
  full text past the history.
- `leaving_drops_documents_nobody_has_open_and_notifies_peer_left`.
- `a_participant_that_falls_behind_is_ended_and_the_room_keeps_going`, with
  the limit lowered and one participant never draining: the others keep
  getting events, and the slow one gets `Ended(FellBehind)`.
- `paths_outside_the_root_and_large_texts_are_dropped`.
- `concurrent_pushes_from_three_participants_converge`: three threads push
  random edits through their replicas, and all texts match at quiescence.

## Implementation notes

- **Reused**: card 01's `Authority` (`receive`, `changes_since`),
  `transform`, `ChangeSet::split`, `Replica` in the tests,
  `fe_host::Subscription` for each participant's events (as
  `fe_project::LocalWatch` builds one), `fe_host::DiskStamp`, and the
  existing `tests/support` helpers (`change`, `string`, `raw_edits`,
  `changeset`).
- **Transform, then split.** A push's changes are moved past the concurrent
  changes whole, as the sender's replica moved those past its in-flight
  changes, and only then split at `MAX_CHUNK`. Each part is applied as a
  revision of its own (`Authority::receive` at the current revision, which
  only checks and applies), so every other replica, and every later change
  rebased by the authority, goes through the same parts in turn.
  `a_large_change_concurrent_with_another_converges` covers it.
- **Shared later (follow-up)**: that rebase step, `rebase` at
  `crates/fe-collab/src/local.rs:558`, repeats the transform loop of
  `Authority::receive` (`crates/fe-collab/src/authority.rs:103`), and also
  returns the concurrent changes moved past the sender's, which the room
  needs to map the push's selection. `authority.rs` is outside this card's
  scope; `Authority` could expose a `rebase` that `receive` and the room
  both use.
- **One `Acked` per push, not per revision.** The spec says one per applied
  revision, but `Replica::ack(rev)` takes the *last* revision of the batch in
  flight (card 01's protocol and its convergence test send one ack per
  send), and a split push makes more revisions than the sender sent. A push
  that comes to nothing (a replica's buffered change can be cancelled by
  another's) is acknowledged at the current revision
  (`a_batch_that_cancels_out_is_acknowledged`).
- `DropReason::Invalid` is added for changes that don't fit the text at
  their base. Ranges are checked against that text before anything else is
  done with them. A push to a document the pusher hasn't open gets
  `Dropped Stale`. Any `Dropped` also takes the participant off the
  document until it reopens it.
- **Size**: `MAX_TEXT` applies to the room's text when the document exists,
  to the opener's when it starts it, and to what a push would leave
  (`Dropped TooLarge` for the pusher, nothing applied).
- **Queue**: each participant has an outbox (a `VecDeque` plus byte count)
  that the room adds to under its lock without waiting. A relay thread for
  each participant hands events to the `Subscription` through a rendezvous
  channel, so the room knows what is still unread. On overflow the unread
  events are thrown away in favour of `Ended(FellBehind)` (the relay may
  already hold one event, which arrives first), and the participant is
  removed as if it had left, once the event that overflowed it has gone to
  everyone. A room that eviction leaves empty is removed, at join too.
- `Ended(Closed)` is sent to everyone when `LocalRooms` is dropped, after
  what they still have unread.
- A room holds at most 256 participants, one for each colour; the next
  joiner gets an error until one leaves.
- **Presence** offsets map with `Bias::Left`. A push's selection is in the
  sender's text, so it is mapped through the concurrent changes moved past
  the sender's. Stored presences current before a push are mapped through
  the changes it applied, so a batch longer than the history keeps them.
  Older ones are mapped through the history, so `Joined` always carries
  current offsets. Offsets past the text at their revision, or at a
  revision outside the history, are dropped and `line` is kept.
