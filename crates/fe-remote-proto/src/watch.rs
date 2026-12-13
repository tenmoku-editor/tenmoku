//! Channel 2's bodies: `WatchHost` (§ 5).

use crate::PathBytes;
use serde::{Deserialize, Serialize};

/// A `Request` body on channel 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WatchOp {
    /// Watches `root` recursively. The request stays open: each `Data`
    /// frame is a batch of changes, a `Vec<FsChange>`, until `Cancel`. The
    /// first batch is empty, and comes once the watch is in place: a change
    /// made after it is reported. A watch that can't start ends with the
    /// error instead.
    Watch { root: PathBytes },
    /// A `Watch` that stays the session's when the link drops: the host
    /// keeps watching, and records what changes for the client's return
    /// (D § 3). It ends as `Watch` does, on `Cancel` only.
    Resumable {
        root: PathBytes,
        /// Names the watch within its session, the same on every link.
        key: u64,
        /// `None` to start it. After a dropped link, the changes received
        /// on it so far: the reply, after its empty first batch, goes on
        /// from there with what the host kept (D § 7), or with a
        /// `Rescan` where it kept too little or has no such watch, as on a
        /// fresh session.
        received: Option<u64>,
    },
}

/// fe-project's `FsChange`: something that may have changed on the host.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FsChange {
    /// Something at this path may have been created, changed or removed.
    Path(PathBytes),
    /// Events were dropped or coalesced; anything may have changed.
    Rescan,
}
