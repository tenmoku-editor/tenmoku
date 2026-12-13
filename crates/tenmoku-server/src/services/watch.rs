//! Channel 2: a `Watch` is a `WatchHost::watch` subscription, streamed to
//! the client batch by batch until it cancels (D § 2.2, § 5). The batches
//! are the host's `FsChange`s, the wire type unchanged.
//!
//! The host's batches are never held up (as `WatchHost` has them), so
//! until they go they collect in the watch's dirty set, each path once.
//! Past [`PENDING_MOST`] paths the set becomes a single `Rescan`, which
//! covers whatever else changes until it is sent.
//!
//! A `Resumable` watch belongs to its session, in its [`Watches`], not to
//! the link: while the session is detached it keeps watching and recording
//! into that set. The same watch asked for on the resumed session takes it
//! up (D § 7). What was sent into a dying link may never have arrived, so
//! the last [`PENDING_MOST`] changes sent are kept too, and the client says
//! how many it has received: the rest go again, ahead of the dirty set. A
//! session that has no such watch answers with a `Rescan`.
//!
//! A lost link's request may still be running when the next link's asks for
//! the watch. Each link of a session has a number ([`Watches::relink`]),
//! and only the latest one's requests take a watch up, rewinding it and
//! taking it over in one step.

use super::pump::{Mailbox, Pumped, pump};
use super::{absolute, io_failure, send_batched};
use crate::convert;
use fe_host::{FsChange, WatchHost};
use fe_remote_proto::{Incoming, IoError, IoKind, Status, WatchOp};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// The paths that may wait for the client before they become a `Rescan`.
const PENDING_MOST: usize = 10_000;

/// A session's resumable watches.
#[derive(Default)]
pub(crate) struct Watches(Mutex<Table>);

#[derive(Default)]
struct Table {
    /// The number of the link that serves the session now.
    link: u64,
    /// By their keys.
    kept: HashMap<u64, Arc<Watched>>,
}

/// A request's hold on a watch.
struct Held {
    watched: Arc<Watched>,
    holder: u64,
    mailbox: Arc<Mailbox<(), ()>>,
}

/// One watch of the host's, for as long as this is held.
struct Watched {
    root: PathBuf,
    /// Shared with the thread that forwards the host's batches into it.
    record: Arc<Mutex<Record>>,
    /// Stops the watch when dropped, which ends that thread.
    _source: Mutex<Box<dyn Send>>,
}

/// What a watch has seen and what has become of it.
#[derive(Default)]
struct Record {
    /// Not yet sent.
    dirty: Dirty,
    /// The last changes sent, which the client may not have.
    sent: VecDeque<FsChange>,
    /// The changes sent in all, `sent`'s last among them.
    count: u64,
    /// The request that sends it now: each takes a number over the last's,
    /// so one left from a lost link takes nothing more.
    holder: u64,
    /// Wakes that request; `None` while there is none.
    mailbox: Option<Arc<Mailbox<(), ()>>>,
    /// The host stopped watching of its own accord.
    ended: bool,
}

/// The changes waiting, each path once.
#[derive(Default)]
struct Dirty {
    changes: Vec<FsChange>,
    paths: HashSet<PathBuf>,
}

impl Dirty {
    fn add(&mut self, change: FsChange) {
        if self.changes.first() == Some(&FsChange::Rescan) {
            return;
        }
        if let FsChange::Path(path) = &change {
            if !self.paths.insert(path.clone()) {
                return;
            }
            if self.paths.len() <= PENDING_MOST {
                self.changes.push(change);
                return;
            }
        }
        self.paths = HashSet::new();
        self.changes = vec![FsChange::Rescan];
    }

    fn take(&mut self) -> Vec<FsChange> {
        self.paths.clear();
        std::mem::take(&mut self.changes)
    }
}

impl Record {
    fn wake(&self) {
        if let Some(mailbox) = &self.mailbox
            && !self.dirty.changes.is_empty()
        {
            mailbox.merge(vec![()], |waiting, wake| *waiting = wake);
        }
    }

    /// A new request's hold on the watch: its number, and what wakes it.
    fn attach(&mut self) -> (u64, Arc<Mailbox<(), ()>>) {
        let mailbox = Mailbox::new();
        self.holder += 1;
        self.mailbox = Some(mailbox.clone());
        self.wake();
        if self.ended {
            mailbox.end(None);
        }
        (self.holder, mailbox)
    }

    /// The changes for `holder` to send now.
    fn take(&mut self, holder: u64) -> Vec<FsChange> {
        if self.holder != holder {
            return Vec::new();
        }
        let changes = self.dirty.take();
        self.count += changes.len() as u64;
        self.sent.extend(changes.iter().cloned());
        let over = self.sent.len().saturating_sub(PENDING_MOST);
        self.sent.drain(..over);
        changes
    }

    /// Goes back to where the client is, `received` changes in.
    fn resume(&mut self, received: u64) {
        let missed = (self.count.checked_sub(received))
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n <= self.sent.len());
        let waiting = self.dirty.take();
        match missed {
            Some(missed) => {
                for change in self.sent.split_off(self.sent.len() - missed) {
                    self.dirty.add(change);
                }
            }
            None => {
                self.sent.clear();
                self.dirty.add(FsChange::Rescan);
            }
        }
        for change in waiting {
            self.dirty.add(change);
        }
        self.count = received;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Watched {
    fn hold(self: Arc<Self>) -> Held {
        let (holder, mailbox) = lock(&self.record).attach();
        Held {
            watched: self,
            holder,
            mailbox,
        }
    }
}

impl Watches {
    /// The number of the session's next link, past which the ones before
    /// take up no watch.
    pub(crate) fn relink(&self) -> u64 {
        let mut table = lock(&self.0);
        table.link += 1;
        table.link
    }

    /// Takes up the watch `key` of `root` for a request of link `link`,
    /// set back to where its client is. `None` if there's no such watch, or
    /// a later link has taken the session.
    fn resume(&self, link: u64, key: u64, root: &Path, received: u64) -> Option<Held> {
        let table = lock(&self.0);
        let watched = (table.kept.get(&key))
            .filter(|w| table.link == link && w.root == root)?
            .clone();
        // Rewound and taken over under one lock, so the holder before can't
        // take what goes again.
        let mut record = lock(&watched.record);
        record.resume(received);
        let (holder, mailbox) = record.attach();
        drop(record);
        Some(Held {
            watched,
            holder,
            mailbox,
        })
    }

    /// Keeps `watched` as the watch `key`, held by a request of link
    /// `link`. `None`, keeping nothing, if a later link has the session.
    fn keep(&self, link: u64, key: u64, watched: Arc<Watched>) -> Option<Held> {
        let mut table = lock(&self.0);
        if table.link != link {
            return None;
        }
        let held = watched.clone().hold();
        let replaced = table.kept.insert(key, watched);
        // Dropped once the table is unlocked: stopping a watch takes a while.
        drop(table);
        drop(replaced);
        Some(held)
    }

    /// Lets go of the watch `key`, unless a request after `holder`'s has
    /// taken it up.
    fn forget(&self, key: u64, holder: u64) {
        let mut table = lock(&self.0);
        if (table.kept.get(&key)).is_some_and(|w| lock(&w.record).holder == holder) {
            let gone = table.kept.remove(&key);
            drop(table);
            drop(gone);
        }
    }
}

/// Starts watching `root`. With `received`, the client had this watch and
/// the session doesn't, so what changed meanwhile isn't known.
fn start(host: &dyn WatchHost, root: PathBuf, received: Option<u64>) -> io::Result<Arc<Watched>> {
    let (changes, source) = host.watch(&root)?.into_parts();
    let mut record = Record {
        count: received.unwrap_or(0),
        ..Record::default()
    };
    if received.is_some() {
        record.dirty.add(FsChange::Rescan);
    }
    let record = Arc::new(Mutex::new(record));
    let forwarding = record.clone();
    std::thread::Builder::new()
        .name("watch-forward".into())
        .spawn(move || {
            while let Ok(batch) = changes.recv() {
                let mut record = lock(&forwarding);
                for change in batch {
                    record.dirty.add(change);
                }
                record.wake();
            }
            let mut record = lock(&forwarding);
            record.ended = true;
            if let Some(mailbox) = &record.mailbox {
                mailbox.end(None);
            }
        })?;
    Ok(Arc::new(Watched {
        root,
        record,
        _source: Mutex::new(source),
    }))
}

pub(super) fn serve(host: &dyn WatchHost, watches: &Watches, link: u64, incoming: Incoming) {
    let (root, key, received) = match incoming.op::<WatchOp>() {
        Ok(WatchOp::Watch { root }) => (root, None, None),
        Ok(WatchOp::Resumable {
            root,
            key,
            received,
        }) => (root, Some(key), received),
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError {
                kind: IoKind::InvalidData,
                message: e.to_string(),
            }));
            return;
        }
    };
    let mut reply = incoming.stream;
    let held = absolute(&root).and_then(|root| {
        let had = key.zip(received);
        if let Some(held) = had.and_then(|(key, n)| watches.resume(link, key, &root, n)) {
            return Ok(Some(held));
        }
        let watched = start(host, root, received)?;
        Ok(match key {
            Some(key) => watches.keep(link, key, watched),
            None => Some(watched.hold()),
        })
    });
    let Held {
        watched,
        holder,
        mailbox,
    } = match held {
        Ok(Some(held)) => held,
        // A later link has the session: this one is gone.
        Ok(None) => {
            let _ = reply.end(Status::Cancelled);
            return;
        }
        Err(e) => {
            let _ = reply.end(io_failure(&e));
            return;
        }
    };
    // The watch is in place: a change from now on is reported.
    let _ = reply.send(&Vec::<fe_remote_proto::FsChange>::new());
    let pumped = pump(
        &mut reply,
        &mailbox,
        |reply, _| {
            let batch = lock(&watched.record).take(holder);
            let batch = batch.iter().map(convert::fs_change);
            send_batched(reply, batch, usize::MAX, |batch| batch)
        },
        // The host stopped watching of its own accord.
        |_, _| Status::Ok,
    );
    // A reply that can't end has lost its link rather than been cancelled:
    // the session's watch goes on recording.
    let lost = pumped == Pumped::Stopped && reply.end(Status::Cancelled).is_err();
    if let Some(key) = key
        && !lost
    {
        watches.forget(key, holder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_host::Subscription;
    use std::sync::mpsc::{self, Sender};

    /// Watches that report nothing: the tests record changes themselves.
    struct Quiet(Sender<Sender<Vec<FsChange>>>);

    impl WatchHost for Quiet {
        fn watch(&self, _root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
            let (tx, rx) = mpsc::channel();
            let _ = self.0.send(tx);
            Ok(Subscription::new(rx, ()))
        }
    }

    fn watched() -> Arc<Watched> {
        let host = Quiet(mpsc::channel().0);
        start(&host, "/project".into(), None).unwrap()
    }

    fn change(name: &str) -> FsChange {
        FsChange::Path(Path::new("/project").join(name))
    }

    fn record(held: &Held, name: &str) {
        lock(&held.watched.record).dirty.add(change(name));
    }

    fn take(held: &Held) -> Vec<FsChange> {
        lock(&held.watched.record).take(held.holder)
    }

    /// The old request is still running when the new link takes the watch.
    #[test]
    fn a_holder_from_before_takes_nothing_of_what_goes_again() {
        let watches = Watches::default();
        let old = watches.keep(0, 7, watched()).unwrap();
        record(&old, "a");
        assert_eq!(take(&old), [change("a")]);
        record(&old, "b");
        let link = watches.relink();
        let new = watches.resume(link, 7, Path::new("/project"), 0).unwrap();
        assert_eq!(take(&old), []);
        assert_eq!(take(&new), [change("a"), change("b")]);
    }

    /// The old request only gets to the watch once the new link has it.
    #[test]
    fn a_request_of_an_earlier_link_takes_no_watch_up() {
        let watches = Watches::default();
        let link = watches.relink();
        let new = watches.keep(link, 7, watched()).unwrap();
        record(&new, "a");
        let root = Path::new("/project");
        assert!(watches.resume(0, 7, root, 0).is_none());
        assert!(watches.keep(0, 7, watched()).is_none());
        assert_eq!(take(&new), [change("a")]);
        assert!(Arc::ptr_eq(&new.watched, &lock(&watches.0).kept[&7]));
    }
}
