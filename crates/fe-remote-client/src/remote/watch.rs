//! [`WatchHost`] over channel 2: a `Watch` request that stays open, each
//! of its `Data` frames a batch of changes (D § 5).
//!
//! The server's first batch is empty and says the watch is in place, so
//! `watch` returns once it has come, as the local impl returns once its
//! watcher is: a change made after that is reported. A thread then feeds
//! the subscription until it is dropped, which cancels the request
//! ([`super::follow`]).
//!
//! The watch is resumable ([`WatchOp::Resumable`]): the session's host side
//! goes on watching through a dropped link. On the next connection the
//! thread asks for it again, saying how many changes it has received, and
//! gets the rest as [`FsChange::Path`]s (D § 7), or a [`FsChange::Rescan`]
//! if they were too many to keep or the session is a fresh one.

use super::follow::{Follow, follow};
use super::{RemoteHost, wire};
use fe_host::{FsChange, Subscription, WatchHost};
use fe_remote_proto::{Stream, WatchOp, chan};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// The next watch's key: its session is this process's alone, so no two
/// watches of one have the same.
static NEXT_KEY: AtomicU64 = AtomicU64::new(0);

impl WatchHost for RemoteHost {
    fn watch(&self, root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
        let op = WatchOp::Resumable {
            root: wire::bytes(root),
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            received: None,
        };
        follow(
            &self.conn,
            Follow {
                chan: chan::WATCH,
                op,
                name: "remote-watch",
                decode: batch,
                delivered: |op, batch| {
                    if let WatchOp::Resumable { received, .. } = op {
                        *received.get_or_insert(0) += batch.len() as u64;
                    }
                },
                again: |op| {
                    if let WatchOp::Resumable { received, .. } = op {
                        received.get_or_insert(0);
                    }
                },
            },
        )
    }
}

/// A batch of changes; none for an empty one, such as the first.
fn batch(stream: &Stream, bytes: &[u8]) -> io::Result<Option<Vec<FsChange>>> {
    let batch = (stream.decode::<Vec<fe_remote_proto::FsChange>>(bytes)).map_err(wire::invalid)?;
    Ok((!batch.is_empty()).then(|| batch.iter().map(wire::fs_change).collect()))
}
