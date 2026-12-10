//! Channel 6's bodies: live pairing's rooms (fe-collab's `RoomHost`), as
//! the host's daemon serves them to every session on it
//! (`live-pairing/design.md` § 2.2, § 2.4).

use crate::{DiskStamp, PathBytes};
use serde::{Deserialize, Serialize};

/// The longest participant name, in bytes, a `Join` may give.
pub const MAX_NAME: usize = 256;
/// The longest path, in bytes, an op may name.
pub const MAX_PATH: usize = 4096;
/// The most selections a presence may hold.
pub const MAX_SELECTIONS: usize = 1024;

/// A `Request` body on channel 6. Paths are absolute on the host. All but
/// `Join` end at once, with `End(Ok)`, or with an error when `me` isn't a
/// participant this link joined: what comes of them arrives on that
/// participant's join stream. One that names a path over [`MAX_PATH`]
/// bytes, a name over [`MAX_NAME`] or a presence of more than
/// [`MAX_SELECTIONS`] is refused, so that each peer fits a frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CollabOp {
    /// Joins the pairing session on `root` as `name`. It stays open, and
    /// each `Data` on it is a [`CollabEvent`] for this participant, the
    /// first [`CollabEvent::Joined`]. `Cancel`, or the link going, leaves.
    Join { root: PathBytes, name: String },
    /// Shares the document at `path`, whose text here follows the request
    /// as `FsOp::WriteAtomic`'s bytes do: exactly `len` bytes of UTF-8, in
    /// `\n` line endings, as [`CollabEvent::OpenedText`] chunks of at most
    /// [`crate::CHUNK`] on the same channel and id. With `since`, the
    /// revision this participant last had.
    Open {
        me: u64,
        path: PathBytes,
        since: Option<u64>,
        len: u64,
    },
    /// Stops sharing the document at `path`.
    Close { me: u64, path: PathBytes },
    /// Changes made one after another against revision `base`, and, if
    /// given, this participant's presence once they apply.
    Push {
        me: u64,
        path: PathBytes,
        base: u64,
        changes: Vec<WireChange>,
        selection: Option<WirePresence>,
    },
    /// Where this participant now is.
    Presence { me: u64, presence: WirePresence },
    /// This participant saved the document at revision `rev`, which left
    /// the file as `stamp` says.
    Saved {
        me: u64,
        path: PathBytes,
        rev: u64,
        stamp: DiskStamp,
    },
}

/// A `Data` body on channel 6: on a join stream, fe-collab's `RoomEvent`
/// for its participant, in the order the room sent them; and, from the
/// client, an `Open`'s text as `OpenedText` chunks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CollabEvent {
    /// This participant joined as `me`, the id its ops name; `peers` are
    /// the others, with their last presence. When they don't all fit one
    /// frame, the `more` [`CollabEvent::MorePeers`] right after it hold the
    /// rest.
    Joined {
        me: u64,
        peers: Vec<WirePeer>,
        more: u32,
    },
    /// More of the peers of the `Joined` before it.
    MorePeers(Vec<WirePeer>),
    PeerJoined(WirePeer),
    PeerLeft(u64),
    /// The document at `path` is shared, at revision `rev`. With `len`,
    /// the room's text, which replaces this participant's, follows as
    /// exactly `len` bytes of `OpenedText` chunks.
    Opened {
        path: PathBytes,
        rev: u64,
        len: Option<u64>,
    },
    /// A chunk of a text, at most [`crate::CHUNK`] bytes, cut anywhere,
    /// even inside a char.
    OpenedText(#[serde(with = "serde_bytes")] Vec<u8>),
    /// Participant `by` changed the document, making revision `rev`. When
    /// its edits don't all fit one frame, `changes` holds the first of them
    /// and the `more` [`CollabEvent::MoreEdits`] right after it the rest,
    /// in order: the revision is all of them.
    Changed {
        path: PathBytes,
        rev: u64,
        by: u64,
        changes: WireChange,
        check: Option<u64>,
        more: u32,
    },
    /// More of the edits of the `Changed` before it.
    MoreEdits(WireChange),
    /// This participant's changes applied, the last of them as `rev`.
    Acked {
        path: PathBytes,
        rev: u64,
        check: Option<u64>,
    },
    Presence {
        peer: u64,
        presence: WirePresence,
    },
    Saved {
        path: PathBytes,
        rev: u64,
        by: u64,
        stamp: DiskStamp,
    },
    /// The document at `path` isn't shared with this participant any more.
    Dropped {
        path: PathBytes,
        reason: DropReason,
    },
    /// This participant is out of the room: the join stream ends after it.
    Ended(EndReason),
}

/// fe-collab's `ChangeSet`: each edit's byte range in the text it applies
/// to, start and end, and the text that replaces it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireChange {
    pub edits: Vec<(u64, u64, String)>,
}

/// fe-collab's `Presence`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WirePresence {
    pub path: PathBytes,
    pub rev: u64,
    /// Each selection's anchor and head, as byte offsets, the primary
    /// first.
    pub selections: Vec<(u64, u64)>,
    pub line: u32,
    pub top_line: f32,
    pub active: bool,
}

/// fe-collab's `Peer`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WirePeer {
    pub id: u64,
    pub name: String,
    pub color: u8,
    pub presence: Option<WirePresence>,
}

/// fe-collab's `DropReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropReason {
    Stale,
    Invalid,
    TooLarge,
    NotUnderRoot,
}

/// fe-collab's `EndReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndReason {
    FellBehind,
    Closed,
}
