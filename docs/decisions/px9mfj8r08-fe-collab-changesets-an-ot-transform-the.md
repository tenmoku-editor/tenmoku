# Live pairing's merge engine: OT with one authority (T466)

Live pairing (design § 2.1) merges concurrent edits of one document by
operational transformation, with the host as the one authority that orders
changes. It doesn't use a CRDT. The engine is `crates/fe-collab`; this card
lands it with nothing calling it yet.

## Why OT with one authority, not a CRDT

- **fe-buffer stays the one model of text.** A buffer already has anchors,
  the origin-scoped undo tree, provenance and the edit log, and every view
  reads it. A CRDT would bring a second model of the text, whose ids every
  anchor, selection and undo entry would have to map to and from. OT's unit
  is a `ChangeSet`, which is a buffer batch (`BufferEvent::Edited`) as it
  stands, and a peer's change lands through `Buffer::edit` like any other.
- **The remote stack already has one authority per host** (remote
  development, `docs/decisions/j8wvgszah0-remote-development.md` § 3: one
  daemon per host, which holds the files' sessions). The authority puts
  every change in one order of revisions. A client only ever transforms
  against changes the authority ordered, so only TP1 has to hold:
  `apply(apply(s, a), b') == apply(apply(s, b), a')`. TP2, which makes
  peer-to-peer OT hard and is what a CRDT pays for in metadata, is never
  needed.
- **Undo stays the user's own.** Peer edits land under `Origin::Peer(name)`,
  so `undo(Origin::User)` passes over them, and reports a conflict when a
  peer has since changed the text the user's edit wrote, as for any other
  origin today.

## The shape

- `ChangeSet`: sorted, non-overlapping byte edits, normalised as
  `Buffer::edit` normalises a batch (`fe_buffer::normalize` and
  `normalize_newlines`, made public, not copied), so a buffer applies a
  peer's change exactly as the authority did. `split` cuts one into
  parts that insert at most so many bytes each, at char boundaries, for the
  wire's body cap.
- `transform(a, b)`: both changesets are walked as keep / insert / delete
  steps over the same text. At one offset, `a`'s insertion goes left, so the
  caller passes the change the authority applied first as `a`. An insertion
  strictly inside the other side's deletion survives, since the deletion is
  per byte and splits around it. Bytes both delete are deleted once. A
  replacement is a deletion with an insertion at its start. Insertions are
  never split, so offsets stay on char boundaries.
- `Authority`: the text, the revision, and the changes of the latest
  revisions (1,000 or 4 MiB, whichever comes first). An incoming batch is
  transformed past the history after its base, history first, and each
  changeset takes the next revision. Every 64th revision carries
  `undo_store::text_hash` of the text, for replicas to detect drift. A base
  outside the history is `Refused::Stale`. A change that doesn't fit the
  text it was made for (a range past its end, checked before transforming,
  or off a char boundary, checked after) is `Refused::Invalid`, so a bad
  message can't panic the host. Nothing of a
  refused batch applies.
- `Replica`: ot.js's client: at most one batch in flight, later local
  changes buffered behind it, and remote changes transformed past both,
  remote first, which is the same priority the authority gave them.

## Tests

`crates/fe-collab/tests/transform.rs` checks TP1 over 2,048 random pairs of
changesets on texts with CJK and emoji, and `tests/convergence.rs` runs three
replicas and an authority under random schedules of edits, sends and
deliveries until every replica holds the authority's text.
