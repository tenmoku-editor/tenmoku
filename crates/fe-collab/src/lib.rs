//! Live pairing's merge engine: how concurrent edits of one text by several
//! people converge.
//!
//! - [`ChangeSet`] is one batch of edits to a text, as a buffer applies it
//!   and as participants send it.
//! - [`transform`] moves two changesets to one text past each other, so
//!   either order of applying them gives the same text (TP1).
//! - [`Authority`] is the host's copy of a document. It puts every change in
//!   one order of revisions, transforming each past the changes applied since
//!   the revision it was made against.
//! - [`Replica`] is one participant's state for a document: ot.js's client
//!   state machine, which keeps at most one batch in flight and transforms
//!   others' changes past its own.
//! - [`RoomHost`] is a pairing session on a folder: who is in it, the
//!   documents they share, and one ordered stream of [`RoomEvent`]s for each
//!   participant. [`LocalRooms`] holds rooms in this process, on the host.
//!
//! One authority orders all changes, so only TP1 has to hold, not TP2 as a
//! peer-to-peer scheme or a CRDT would need
//! (`docs/decisions/px9mfj8r08-fe-collab-changesets-an-ot-transform-the.md`).
//! Participants' edits land in their buffers under
//! [`Origin::Peer`](fe_buffer::Origin::Peer), so each user's undo takes
//! back only their own.
//!
//! This crate must never depend on GPUI.

mod authority;
mod change;
mod local;
mod replica;
mod room;
mod transform;

pub use authority::{Applied, Authority, CHECK_EVERY, MAX_BYTES, MAX_REVISIONS, Refused};
pub use change::ChangeSet;
pub use local::{LocalRooms, MAX_CHUNK, MAX_TEXT, QUEUE_LIMIT};
pub use replica::{Replica, Send};
pub use room::{
    DropReason, EndReason, Peer, PeerId, Presence, RoomEvent, RoomHost, RoomOps, RoomSession,
};
pub use transform::{transform, transform_seq};
