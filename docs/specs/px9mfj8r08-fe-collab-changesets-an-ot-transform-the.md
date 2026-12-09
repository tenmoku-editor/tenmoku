---
task_uid: "01m9cddmaj2wjsgppx9mfj8r08"
task: "T466"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-collab tests in tests/transform.rs pass: concurrent_inserts_at_one_offset_put_the_first_applied_left, a_deletion_keeps_text_inserted_inside_it, overlapping_deletions_delete_once, split_composes_to_the_whole, and tp1_holds_for_random_changes (a proptest of at least 2,000 cases over UTF-8 texts with CJK and emoji: applying a then b' equals applying b then a')"
    required: true
    manual: false
  - id: "C2"
    text: "fe-collab tests in tests/convergence.rs pass: three_replicas_converge_under_random_schedules (a proptest: three Replicas and one Authority under random sends, acks and deliveries; at quiescence every replica's text equals the authority's and every check a replica evaluates passes), replicas_apply_through_a_buffer_with_the_peer_origin (real fe_buffer::Buffers converge, and a User undo takes back only that user's edit), a_base_older_than_the_history_is_stale"
    required: true
    manual: false
  - id: "C3"
    text: "fe-buffer test a_peer_edit_is_authored_by_the_peer_and_user_undo_skips_it passes (tests/peer_origin.rs): an Origin::Peer edit shows as Author::Peer in provenance(), and undo of Origin::User leaves it"
    required: true
    manual: false
  - id: "C4"
    text: "scripts/check-no-gpui.sh prints ok: fe-collab; fe-collab adds no external crate to Cargo.lock; fe-buffer's normalize, offset mapping and differing_ranges are made public rather than copied; cargo nextest run -p fe-buffer passes with its existing tests unchanged"
    required: true
    manual: false
---

# fe-collab: changesets, an OT transform, the host's authority and the client's replica, so concurrent edits of one text converge; fe-buffer gains a Peer origin (live pairing 1/8) (Mac T2453)

# fe-collab: changesets, transform, the authority and the replica, and Origin::Peer

Live pairing, phase 1, card 1 of 8 (user request 2026-12-09; the design is
`live-pairing/design.md`, § 2.1). This card is the merge engine and nothing
else: a new GPUI-free crate `fe-collab` that holds the batch-of-edits type,
the OT transform over it, the host-side authority that orders changes, and
the client-side replica state machine. fe-buffer also gains a `Peer` origin
and author. Nothing calls any of it yet, so it lands with no visible change.

## Why OT with one authority, not a CRDT

See design § 2.1. In short: fe-buffer is already the one model of text, with
anchors, an origin-scoped undo tree (T2300), provenance and an edit log. The
remote stack already has one authority per host (D § 3,
`docs/decisions/j8wvgszah0-remote-development.md`), so only TP1 has to hold.
Record this in the card's decision file.

## The crate

`crates/fe-collab`, a workspace member like `crates/fe-host`: its own
`Cargo.toml` with `[lints] workspace = true`, and an entry in the root
`Cargo.toml`'s `[workspace.dependencies]` (`fe-collab = { path =
"crates/fe-collab" }`). Dependencies are fe-buffer and fe-text only (fe-host
comes in card 02), with proptest and rand as dev-dependencies, which are
already in the workspace. No new external crate. It must pass
`scripts/check-no-gpui.sh` (`ok: fe-collab`). The crate docs say it must
never depend on GPUI, as fe-buffer's do.

### `change.rs`: `ChangeSet`

- `ChangeSet { edits: Vec<(Range<usize>, Arc<str>)> }`: byte ranges in the
  coordinates of the text it applies to, sorted and non-overlapping, with
  no-ops dropped. `ChangeSet::new(edits)` normalises through fe-buffer's
  `edit::normalize` (`crates/fe-buffer/src/edit.rs`), which this card makes
  `pub` and re-exports from `fe_buffer`. Don't write a second normaliser.
- `ChangeSet::from_batch(edits: &[fe_buffer::Edit], after: &Text)`: the
  changeset of one `BufferEvent::Edited` batch. Each `Edit`'s `old` range, and
  the text at its `new` range in `after`.
- `apply(&self, text: &Text) -> Text`, `is_empty`, and `len_after(base_len)`.
- `split(self, max_inserted: usize) -> Vec<ChangeSet>`: sequential
  changesets, each inserting at most `max_inserted` bytes, split only at char
  boundaries, whose composition equals `self`. The wire caps a body
  (design § 2.4).
- `map_offset(&self, offset, bias: Bias) -> usize`: where an offset of the
  base text lands after the change, for selections and presence. This is the
  same rule as fe-buffer's `map_offset`. Reuse `fe_buffer`'s mapping (expose a
  `pub fn map_offset(edits: &[Edit], …)` if needed) rather than reimplementing
  it.

### `transform.rs`

`transform(a: &ChangeSet, b: &ChangeSet) -> (ChangeSet, ChangeSet)`. Both
changesets apply to the same text. It returns `a'`, which applies after `b`,
and `b'`, which applies after `a`, such that `apply(apply(s, a), b') ==
apply(apply(s, b), a')` (TP1). The rules:

- At equal insertion offsets, `a`'s inserted text goes first, to the left.
  The caller passes the change the authority applied first as `a`.
- A deletion range that the other side inserted into, strictly inside it, is
  split around that insertion, which survives. Mapping both ends of the
  deletion would swallow the insertion on one side only, which breaks TP1.
- Overlapping deletions delete their overlap once.
- A replacement is a deletion plus an insertion at its start.
- Offsets stay on UTF-8 char boundaries. They only ever move by whole
  inserted strings, or to edit boundaries.

Also `transform_seq(a: &ChangeSet, seq: &[ChangeSet]) -> (ChangeSet, Vec<ChangeSet>)`,
which moves `a` across a sequence one changeset at a time.

### `authority.rs`: `Authority`, the host's copy of one document

- `Authority::new(text: Text)`: revision 0. `rev()`, `text()`.
- `receive(&mut self, base: u64, changes: Vec<ChangeSet>) -> Result<Vec<Applied>, Stale>`.
  Each changeset is transformed across the history after `base` (the history
  side goes first, `transform(history, incoming)`), then applied in turn,
  each taking the next revision. `Applied { rev, changes, check: Option<u64> }`
  is what the other participants get. Every 64th revision, `check` carries
  `fe_buffer::undo_store::text_hash` (reused) of the text at that revision.
- The history is bounded: by default the last 1,000 revisions or 4 MiB of
  changes, whichever comes first (`with_limits`). A `base` older than that,
  or newer than `rev()`, is `Stale`.
- `changes_since(rev) -> Option<Vec<(u64, ChangeSet)>>` is for catching up.
- `map_offset_since(rev, offset, bias)` is for presence the room stores.

### `replica.rs`: `Replica`, one client's view of one document

This is ot.js's client state machine (synchronized, awaiting confirmation,
awaiting with a buffer), over changesets:

- `Replica::new(rev)`.
- `local(&mut self, change) -> Option<Send>`. `Send { base, changes }` is
  returned when nothing is in flight. Otherwise the change is buffered.
- `ack(&mut self, rev) -> Option<Send>`: clears the in-flight batch. A
  buffered batch is then returned to send.
- `remote(&mut self, rev, change) -> ChangeSet`: the change, transformed over
  the in-flight and buffered batches (`transform(remote, mine)`, remote
  first), ready for `Buffer::edit` here. The in-flight and buffered batches
  move across it in turn.
- `map_remote_offset(&self, offset, bias)` maps a server-coordinates offset
  (presence) into this client's text.
- `is_synchronized()`, `rev()`, and `check(&self, local: &Text, rev, hash) -> bool`,
  which compares only when synchronized at `rev` and is otherwise `true`.

## fe-buffer: a `Peer` origin

- `Origin::Peer(Arc<str>)` (`crates/fe-buffer/src/buffer.rs:32`), for edits
  another person made, and `Author::Peer(Arc<str>)`
  (`crates/fe-buffer/src/provenance.rs:31`), with the `From<&Origin>` arm.
  That `match` is the only exhaustive one over `Origin` in the workspace
  today. Build the workspace to find any new ones.
- `differing_ranges` (`buffer.rs`, used by `Buffer::reload`) becomes `pub`
  and is re-exported. Card 05 uses it when a clean tab takes the room's text,
  and it is not copied.
- Nothing else changes. `Origin::User` undo already skips other origins'
  transactions, and reports `UndoError::Conflict` when a later edit changed
  the text it wrote. Peer edits get exactly that behaviour.

## Reuse

- `fe_buffer::edit::normalize` and the offset mapping (`edit.rs`), made public
  and not copied.
- `fe_buffer::undo_store::text_hash` (`undo_store.rs:165`) for `check`.
- `fe_text::Text` as the authority's rope.
- The proptest style of `crates/fe-buffer/tests/marker_set.rs`.

## Precedent

New GPUI-free crate: fe-host, T722 / 676875eac (`Cargo.toml`, `Cargo.lock`,
the crate's `Cargo.toml`, `src/lib.rs`, `tests/*.rs`, plus the fe-buffer
change it carried).

## Tests (new files)

- `crates/fe-collab/tests/transform.rs`:
  - `concurrent_inserts_at_one_offset_put_the_first_applied_left`
  - `a_deletion_keeps_text_inserted_inside_it`
  - `overlapping_deletions_delete_once`
  - `tp1_holds_for_random_changes`, a proptest over random UTF-8 texts that
    include CJK and emoji, with 1–4 edits per side, each on char boundaries
  - `split_composes_to_the_whole`
- `crates/fe-collab/tests/convergence.rs`:
  - `three_replicas_converge_under_random_schedules`, a proptest. Three
    replicas and one authority, random local edits, and random interleavings
    of sends, acks and deliveries. At quiescence every replica's text equals
    the authority's, and every `check` the replicas evaluate passes.
  - `replicas_apply_through_a_buffer_with_the_peer_origin`. Remote changes
    applied with `Buffer::edit(…, Origin::Peer(..))` to real `fe_buffer::Buffer`s
    converge. A `User` undo then takes back only that user's last edit, and
    the peer's text stays.
  - `a_base_older_than_the_history_is_stale`.
- `crates/fe-buffer/tests/peer_origin.rs`: a `Peer` edit is attributed to
  `Author::Peer` in `provenance()`, and `undo(&Origin::User)` doesn't touch
  it.

## Implementation notes

- **Reused, made public rather than copied:** `fe_buffer::normalize` and
  `fe_buffer::map_offset` (`crates/fe-buffer/src/edit.rs`), with the
  `Mapping` they take (a `Bias` converts to it, so callers pass a bias);
  `fe_buffer::differing_ranges` and `fe_buffer::normalize_newlines`
  (`buffer.rs`). `ChangeSet::new` treats an edit as `Buffer::edit` does: a
  reversed range end to start, `\r\n` and `\r` to `\n` through
  `normalize_newlines`, then `normalize`. So a peer's change lands in a
  buffer exactly as the authority applied it. Also, `ChangeSet::map_offset` builds the batch's
  `Edit`s and calls `map_offset`. `fe_buffer::undo_store::text_hash` is the
  check hash, and `fe_text::Text` the authority's rope.
- **Scope additions (respec):** `docs/decisions/px9mfj8r08-*.md` for the
  decision file, and `crates/fe-workbench/src/provenance_column.rs`, whose
  `label` matches `Author` exhaustively: `Author::Peer(name)` shows the name,
  as `Author::Host` does. Root `Cargo.toml` and `Cargo.lock` only gain lines
  (shared append-only): the `fe-collab` workspace entry and its lock entry,
  with no external crate. `rand` isn't a dev-dependency: the proptests
  drive every schedule.
- **`Author::Peer` ranks with `User`** in `row_rank` (the provenance gutter's
  pick for a row several authors wrote in): both are people.
- **Departures from the sketch:**
  - `Authority::receive` returns `Result<Vec<Applied>, Refused>`, where
    `Refused` is `Stale` or `Invalid`. Each change is checked against the
    length of the text it was made for before it is transformed, so its
    offsets can't overflow the transform, and against the current text's
    char boundaries after. A bad change would otherwise panic the rope, so
    the host refuses it, and nothing of the batch applies
    (`a_change_outside_its_base_is_invalid_and_changes_nothing`).
  - `split` panics when `max_inserted` is below 4 bytes, since some char
    would then fit in no part (`split_refuses_a_cap_too_small_for_a_char`).
    Every part keeps to the cap.
  - The tests share their fixtures in `crates/fe-collab/tests/support/mod.rs`
    (respec).
  - `ChangeSet`'s edits are private, read by `edits()`, so the sorted,
    normalised invariant holds; `fits(&Text)` and `inserted_len()` are
    added.
  - `Replica::remote` takes the change by reference (`&ChangeSet`), as an
    authority's `Applied` goes to several participants.
  - `Applied::changes` is one `ChangeSet` (one revision each).
  - The defaults are public consts: `CHECK_EVERY` (64), `MAX_REVISIONS`
    (1,000), `MAX_BYTES` (4 MiB). The history counts a changeset's bytes as
    its inserted text plus the size of each edit's entry.
