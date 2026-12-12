//! [`RoomHost`]: a pairing session on a folder, which its participants join
//! to share documents, presence and saves. Each participant gets one ordered
//! stream of [`RoomEvent`]s and sends fire-and-forget requests through
//! [`RoomOps`], as [`fe_host::WatchHost`] has a local impl on the host and a
//! remote one on the client.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_host::{DiskStamp, Subscription};
use fe_text::Text;

use crate::ChangeSet;

/// A participant, unique among a host's rooms for as long as it runs.
pub type PeerId = u64;

/// Where pairing sessions are held: on the host, [`LocalRooms`](crate::LocalRooms).
pub trait RoomHost: Send + Sync {
    /// Joins the pairing session on `root` (absolute, on the host) as
    /// `name`, making it if nobody is in one. The first event is
    /// [`RoomEvent::Joined`]. Dropping the session's
    /// [`events`](RoomSession::events) leaves. Fails when the room is full:
    /// each participant takes one of 256 colours.
    fn join(&self, root: &Path, name: &str) -> io::Result<RoomSession>;
}

/// One participant's place in a room.
pub struct RoomSession {
    pub me: PeerId,
    /// Everything the room tells this participant, in the order it happened.
    /// Dropping it leaves the room.
    pub events: Subscription<RoomEvent>,
    pub ops: Arc<dyn RoomOps>,
}

/// What a participant asks of its room. None waits for an answer: what
/// comes of it arrives in order on the session's events. Each fails only
/// once the participant is no longer in the room.
pub trait RoomOps: Send + Sync {
    /// Shares the document at `path` (absolute, under the room's root),
    /// whose text here is `text`. With `since`, the revision of the room's
    /// text this participant last had, the changes since then follow if the
    /// room still holds them. Answered with [`RoomEvent::Opened`] or
    /// [`RoomEvent::Dropped`].
    fn open(&self, path: &Path, text: &Text, since: Option<u64>) -> io::Result<()>;

    /// Stops sharing the document at `path`.
    fn close(&self, path: &Path) -> io::Result<()>;

    /// Changes to the document at `path`, made one after another against
    /// revision `base`, as [`Replica`](crate::Replica) sends them; and, if
    /// given, this participant's presence once they apply. Answered with
    /// [`RoomEvent::Acked`] or [`RoomEvent::Dropped`].
    fn push(
        &self,
        path: &Path,
        base: u64,
        changes: Vec<ChangeSet>,
        selection: Option<Presence>,
    ) -> io::Result<()>;

    /// Where this participant now is, for the others.
    fn presence(&self, presence: Presence) -> io::Result<()>;

    /// This participant saved the document at `path`, at revision `rev`,
    /// which left the file as `stamp` says.
    fn saved(&self, path: &Path, rev: u64, stamp: DiskStamp) -> io::Result<()>;
}

/// Someone in a room.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub id: PeerId,
    pub name: String,
    /// The lowest index no other participant held when this one joined.
    pub color: u8,
    /// Where they last were, if they've said.
    pub presence: Option<Presence>,
}

/// Where a participant is: their selections in a document and what of it
/// they see.
#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub path: PathBuf,
    /// The room's revision of the document that `selections` are offsets
    /// in.
    pub rev: u64,
    /// Each selection's anchor and head, as byte offsets in the text at
    /// `rev`, the primary first.
    pub selections: Vec<(usize, usize)>,
    /// The primary head's 1-based line: a hint for anyone without the file
    /// open.
    pub line: u32,
    /// The first line the editor shows, as its `top_buffer_line`.
    pub top_line: f32,
    /// Whether the editor has focus.
    pub active: bool,
}

/// What a room tells one participant.
#[derive(Clone, Debug)]
pub enum RoomEvent {
    /// This participant joined: the others, with their last presence.
    Joined {
        peers: Vec<Peer>,
    },
    PeerJoined(Peer),
    PeerLeft(PeerId),
    /// The document at `path` is shared, at revision `rev`. `None` means the
    /// text this participant sent started it, or (when opened with `since`)
    /// that it is caught up to `rev` and the changes after follow as
    /// [`RoomEvent::Changed`]. `Some` is the room's text, which replaces
    /// this participant's.
    Opened {
        path: PathBuf,
        rev: u64,
        text: Option<Text>,
    },
    /// Participant `by` changed the document, making revision `rev`;
    /// `changes` are in the coordinates of revision `rev - 1`, and `check` is
    /// as [`Applied::check`](crate::Applied::check).
    Changed {
        path: PathBuf,
        rev: u64,
        by: PeerId,
        changes: ChangeSet,
        check: Option<u64>,
    },
    /// This participant's changes applied, the last of them as revision
    /// `rev`: what [`Replica::ack`](crate::Replica::ack) takes.
    Acked {
        path: PathBuf,
        rev: u64,
        check: Option<u64>,
    },
    Presence {
        peer: PeerId,
        presence: Presence,
    },
    /// Participant `by` saved the document at revision `rev`.
    Saved {
        path: PathBuf,
        rev: u64,
        by: PeerId,
        stamp: DiskStamp,
    },
    /// The document at `path` isn't shared with this participant (any
    /// more): it gets no more of its events until it opens it again.
    Dropped {
        path: PathBuf,
        reason: DropReason,
    },
    /// This participant is out of the room; nothing follows, but for
    /// [`RoomEvent::Rejoined`] after [`EndReason::Lost`].
    Ended(EndReason),
    /// A remote participant whose link was lost is back in the room, as
    /// `me`, a new id: `peers` are the others. No document is open for it
    /// until it opens one again.
    Rejoined {
        me: PeerId,
        peers: Vec<Peer>,
    },
}

/// Why a room stopped sharing a document with a participant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    /// Changes were made against a revision the room no longer holds, or
    /// to a document this participant hasn't open: opening it again
    /// catches up from the room's text.
    Stale,
    /// Changes didn't fit the text at their base, so this participant's
    /// copy has drifted from the room's: opening it again replaces it.
    Invalid,
    /// The text is larger than a room shares.
    TooLarge,
    /// The path isn't under the room's root.
    NotUnderRoot,
}

/// Why a participant is out of the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// It read its events too slowly, and too many of them queued up.
    FellBehind,
    /// The room's host closed it.
    Closed,
    /// The link to the room's host was lost. Ops fail until
    /// [`RoomEvent::Rejoined`].
    Lost,
}
