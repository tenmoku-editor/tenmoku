//! [`WatchHost`] over channel 2: a `Watch` request that stays open, each
//! of its `Data` frames a batch of changes (D § 5).
//!
//! The server's first batch is empty and says the watch is in place, so
//! `watch` returns once it has come, as the local impl returns once its
//! watcher is: a change made after that is reported. A thread then feeds
//! the subscription until it is dropped, which cancels the request
//! ([`super::follow`]). When the link drops, the thread watches again on
//! the next connection and delivers a [`FsChange::Rescan`], since what
//! changed meanwhile isn't known (phase 9's resume replays the session's
//! dirty set instead).

use super::follow::{Follow, follow};
use super::{RemoteHost, wire};
use fe_host::{FsChange, Subscription, WatchHost};
use fe_remote_proto::{Stream, WatchOp, chan};
use std::io;
use std::path::Path;

impl WatchHost for RemoteHost {
    fn watch(&self, root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
        let op = WatchOp::Watch {
            root: wire::bytes(root),
        };
        follow(
            &self.conn,
            Follow {
                chan: chan::WATCH,
                op,
                name: "remote-watch",
                decode: batch,
                again: || Some(vec![FsChange::Rescan]),
            },
        )
    }
}

/// A batch of changes; none for an empty one, such as the first.
fn batch(stream: &Stream, bytes: &[u8]) -> io::Result<Option<Vec<FsChange>>> {
    let batch = (stream.decode::<Vec<fe_remote_proto::FsChange>>(bytes)).map_err(wire::invalid)?;
    Ok((!batch.is_empty()).then(|| batch.iter().map(wire::fs_change).collect()))
}
