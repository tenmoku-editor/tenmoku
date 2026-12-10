//! [`LocalRooms`]: the host's rooms, held in this process, as
//! `fe_project::LocalWatch` is the host's [`fe_host::WatchHost`].

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak, mpsc},
};

use fe_buffer::Bias;
use fe_host::{DiskStamp, Subscription};
use fe_text::Text;

use crate::{
    Authority, ChangeSet, DropReason, EndReason, MAX_REVISIONS, Peer, PeerId, Presence, Refused,
    RoomEvent, RoomHost, RoomOps, RoomSession, transform,
};

/// The largest text a room shares, in bytes.
pub const MAX_TEXT: usize = 4 << 20;

/// The most text one [`RoomEvent::Changed`] inserts, in bytes: larger
/// changes are [split](ChangeSet::split) into several revisions, so each
/// event fits a protocol chunk.
pub const MAX_CHUNK: usize = 48 << 10;

/// The bytes of events a participant may leave unread, by default, before
/// it is ended with [`EndReason::FellBehind`].
pub const QUEUE_LIMIT: usize = 8 << 20;

/// What an event counts for in a queue on top of the text it carries.
const EVENT_COST: usize = 64;

/// This process's rooms, keyed by root. One per daemon, shared in an `Arc`.
/// Dropping it ends every participant with [`EndReason::Closed`].
pub struct LocalRooms {
    inner: Arc<Inner>,
}

struct Inner {
    rooms: Mutex<Rooms>,
    queue_limit: usize,
}

#[derive(Default)]
struct Rooms {
    by_root: HashMap<PathBuf, Room>,
    next_id: PeerId,
}

impl Default for LocalRooms {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalRooms {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                rooms: Mutex::default(),
                queue_limit: QUEUE_LIMIT,
            }),
        }
    }

    /// Ends a participant once `bytes` of events wait for it, in place of
    /// [`QUEUE_LIMIT`]. An event counts the text it carries plus a small
    /// fixed cost.
    pub fn with_queue_limit(mut self, bytes: usize) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("set before anyone joins")
            .queue_limit = bytes;
        self
    }
}

impl Drop for LocalRooms {
    fn drop(&mut self) {
        let mut rooms = self.inner.lock();
        for (_, room) in rooms.by_root.drain() {
            for member in room.members.values() {
                member.outbox.end(Some(EndReason::Closed));
            }
        }
    }
}

impl RoomHost for LocalRooms {
    fn join(&self, root: &Path, name: &str) -> io::Result<RoomSession> {
        if !root.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("a room's root is absolute: {}", root.display()),
            ));
        }
        let outbox = Arc::new(Outbox::new(self.inner.queue_limit));
        // A rendezvous: the queue is the outbox, whose size the room sees.
        let (tx, rx) = mpsc::sync_channel(0);
        let relay = outbox.clone();
        std::thread::Builder::new()
            .name("collab-room-events".into())
            .spawn(move || {
                while let Some(event) = relay.next() {
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            })?;
        let me = {
            let mut rooms = self.inner.lock();
            let me = rooms.next_id;
            let room = (rooms.by_root)
                .entry(root.to_path_buf())
                .or_insert_with(|| Room::new(root));
            let Some(color) = room.free_color() else {
                outbox.end(None);
                return Err(io::Error::other(format!(
                    "the room on {} is full: every colour is taken",
                    root.display()
                )));
            };
            room.join(me, name, color, outbox);
            room.evict_behind();
            if room.members.is_empty() {
                rooms.by_root.remove(root);
            }
            rooms.next_id += 1;
            me
        };
        let participant = Arc::new(Participant {
            inner: Arc::downgrade(&self.inner),
            root: root.to_path_buf(),
            me,
        });
        Ok(RoomSession {
            me,
            events: Subscription::new(rx, Leave(participant.clone())),
            ops: participant,
        })
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Rooms> {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One participant's handle on its room: its [`RoomOps`].
struct Participant {
    inner: Weak<Inner>,
    root: PathBuf,
    me: PeerId,
}

impl Participant {
    /// Runs `f` on this participant's room, then removes whoever fell
    /// behind meanwhile, and the room if that left it empty.
    fn with_room(&self, f: impl FnOnce(&mut Room)) -> io::Result<()> {
        let gone = || io::Error::new(io::ErrorKind::NotConnected, "not in the room");
        let inner = self.inner.upgrade().ok_or_else(gone)?;
        let mut rooms = inner.lock();
        let room = (rooms.by_root.get_mut(&self.root))
            .filter(|room| room.members.contains_key(&self.me))
            .ok_or_else(gone)?;
        f(room);
        room.evict_behind();
        if room.members.is_empty() {
            rooms.by_root.remove(&self.root);
        }
        Ok(())
    }
}

impl RoomOps for Participant {
    fn open(&self, path: &Path, text: &Text, since: Option<u64>) -> io::Result<()> {
        self.with_room(|room| room.open(self.me, path, text, since))
    }

    fn close(&self, path: &Path) -> io::Result<()> {
        self.with_room(|room| room.close(self.me, path))
    }

    fn push(
        &self,
        path: &Path,
        base: u64,
        changes: Vec<ChangeSet>,
        selection: Option<Presence>,
    ) -> io::Result<()> {
        self.with_room(|room| room.push(self.me, path, base, changes, selection))
    }

    fn presence(&self, presence: Presence) -> io::Result<()> {
        self.with_room(|room| room.presence(self.me, presence))
    }

    fn saved(&self, path: &Path, rev: u64, stamp: DiskStamp) -> io::Result<()> {
        self.with_room(|room| room.saved(self.me, path, rev, stamp))
    }
}

/// A session's events' source: dropping it leaves the room.
struct Leave(Arc<Participant>);

impl Drop for Leave {
    fn drop(&mut self) {
        let _ = self.0.with_room(|room| {
            if let Some(member) = room.members.get(&self.0.me) {
                member.outbox.end(None);
            }
            room.remove(self.0.me);
        });
    }
}

/// The participants on one root and the documents they share.
struct Room {
    root: PathBuf,
    members: BTreeMap<PeerId, Member>,
    docs: HashMap<PathBuf, Doc>,
    /// Participants whose queues overflowed, to remove once the event that
    /// did it has gone to everyone.
    behind: Vec<PeerId>,
}

struct Member {
    peer: Peer,
    outbox: Arc<Outbox>,
}

/// A shared document: its authority, who has it open, and who made each
/// revision the authority still holds.
struct Doc {
    authority: Authority,
    open: BTreeSet<PeerId>,
    /// Each revision's author and check, oldest first; at least as many as
    /// the authority's history.
    made: VecDeque<(u64, PeerId, Option<u64>)>,
}

impl Doc {
    /// Who made revision `rev`, and its check.
    fn made(&self, rev: u64) -> Option<(PeerId, Option<u64>)> {
        let first = self.made.front()?.0;
        let (_, by, check) = *self
            .made
            .get(usize::try_from(rev.checked_sub(first)?).ok()?)?;
        Some((by, check))
    }
}

impl Room {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            members: BTreeMap::new(),
            docs: HashMap::new(),
            behind: Vec::new(),
        }
    }

    /// Queues `event` for `to`, noting it if that overflows its queue.
    fn send(&mut self, to: PeerId, event: RoomEvent) {
        if let Some(member) = self.members.get(&to)
            && !member.outbox.push(event)
        {
            self.behind.push(to);
        }
    }

    /// Queues `event` for everyone but `except`.
    fn send_others(&mut self, except: PeerId, event: &RoomEvent) {
        let others: Vec<PeerId> = (self.members.keys().copied())
            .filter(|id| *id != except)
            .collect();
        for id in others {
            self.send(id, event.clone());
        }
    }

    /// The lowest colour no participant holds, if any is free.
    fn free_color(&self) -> Option<u8> {
        (0..=u8::MAX).find(|color| !self.members.values().any(|m| m.peer.color == *color))
    }

    fn join(&mut self, me: PeerId, name: &str, color: u8, outbox: Arc<Outbox>) {
        let peer = Peer {
            id: me,
            name: name.to_owned(),
            color,
            presence: None,
        };
        let peers = self.members.values().map(|m| m.peer.clone()).collect();
        self.send_others(me, &RoomEvent::PeerJoined(peer.clone()));
        self.members.insert(me, Member { peer, outbox });
        self.send(me, RoomEvent::Joined { peers });
    }

    /// Takes `id` out of the room, as if it left.
    fn remove(&mut self, id: PeerId) {
        if self.members.remove(&id).is_none() {
            return;
        }
        self.docs.retain(|_, doc| {
            doc.open.remove(&id);
            !doc.open.is_empty()
        });
        self.send_others(id, &RoomEvent::PeerLeft(id));
    }

    /// Removes the participants that fell behind, and any that telling the
    /// others pushed over in turn.
    fn evict_behind(&mut self) {
        while let Some(id) = self.behind.pop() {
            self.remove(id);
        }
    }

    /// Whether `path` lies under the root, with no `..` to climb out.
    fn holds(&self, path: &Path) -> bool {
        path.strip_prefix(&self.root).is_ok_and(|rest| {
            rest.components().next().is_some()
                && rest.components().all(|c| matches!(c, Component::Normal(_)))
        })
    }

    /// Stops sharing `path` with `me`, telling it why.
    fn drop_doc(&mut self, me: PeerId, path: &Path, reason: DropReason) {
        self.send(
            me,
            RoomEvent::Dropped {
                path: path.to_path_buf(),
                reason,
            },
        );
        self.close(me, path);
    }

    fn open(&mut self, me: PeerId, path: &Path, text: &Text, since: Option<u64>) {
        if !self.holds(path) {
            return self.drop_doc(me, path, DropReason::NotUnderRoot);
        }
        // The room's text, if it has one: the opener's then gives way to it.
        let size = (self.docs.get(path)).map_or(text.len(), |doc| doc.authority.text().len());
        if size > MAX_TEXT {
            return self.drop_doc(me, path, DropReason::TooLarge);
        }
        let opened = |rev, text| RoomEvent::Opened {
            path: path.to_path_buf(),
            rev,
            text,
        };
        let Some(doc) = self.docs.get_mut(path) else {
            self.docs.insert(
                path.to_path_buf(),
                Doc {
                    authority: Authority::new(text.clone()),
                    open: BTreeSet::from([me]),
                    made: VecDeque::new(),
                },
            );
            return self.send(me, opened(0, None));
        };
        doc.open.insert(me);
        let catch_up = since.and_then(|since| {
            let changes = doc.authority.changes_since(since)?;
            let changed = (changes.into_iter())
                .map(|(rev, changes)| {
                    let (by, check) = doc.made(rev)?;
                    Some(RoomEvent::Changed {
                        path: path.to_path_buf(),
                        rev,
                        by,
                        changes,
                        check,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((since, changed))
        });
        let events = match catch_up {
            Some((since, changed)) => [opened(since, None)].into_iter().chain(changed).collect(),
            None => vec![opened(
                doc.authority.rev(),
                Some(doc.authority.text().clone()),
            )],
        };
        for event in events {
            self.send(me, event);
        }
    }

    fn close(&mut self, me: PeerId, path: &Path) {
        if let Some(doc) = self.docs.get_mut(path) {
            doc.open.remove(&me);
            if doc.open.is_empty() {
                self.docs.remove(path);
            }
        }
    }

    fn push(
        &mut self,
        me: PeerId,
        path: &Path,
        base: u64,
        changes: Vec<ChangeSet>,
        selection: Option<Presence>,
    ) {
        if !self.holds(path) {
            return self.drop_doc(me, path, DropReason::NotUnderRoot);
        }
        let Some(doc) = (self.docs.get_mut(path)).filter(|doc| doc.open.contains(&me)) else {
            return self.drop_doc(me, path, DropReason::Stale);
        };
        let before = doc.authority.rev();
        let before_len = doc.authority.text().len();
        let rebased = match rebase(&doc.authority, base, changes) {
            Ok(rebased) => rebased,
            Err(Refused::Stale) => return self.drop_doc(me, path, DropReason::Stale),
            Err(Refused::Invalid) => return self.drop_doc(me, path, DropReason::Invalid),
        };
        // Split once moved past the concurrent changes, as the sender's
        // replica moved those past its changes whole; each part is then a
        // revision of its own, which every other replica takes in turn.
        let parts: Vec<ChangeSet> = (rebased.changes.into_iter())
            .flat_map(|change| change.split(MAX_CHUNK))
            .collect();
        if parts
            .iter()
            .fold(before_len, |len, part| part.len_after(len))
            > MAX_TEXT
        {
            return self.drop_doc(me, path, DropReason::TooLarge);
        }
        let applied = match doc.authority.receive(before, parts) {
            Ok(applied) => applied,
            Err(_) => return self.drop_doc(me, path, DropReason::Invalid),
        };
        // A batch that came to nothing (the replica's buffered changes can
        // cancel out) is still acknowledged, at the current revision, which
        // every event the sender has queued already reaches.
        let (rev, check) = applied
            .last()
            .map_or((before, None), |last| (last.rev, last.check));
        doc.made.extend(
            applied
                .iter()
                .map(|applied| (applied.rev, me, applied.check)),
        );
        while doc.made.len() > MAX_REVISIONS {
            doc.made.pop_front();
        }
        let others: Vec<PeerId> = (doc.open.iter().copied()).filter(|id| *id != me).collect();
        let changed: Vec<&ChangeSet> = applied.iter().map(|applied| &applied.changes).collect();
        for member in self.members.values_mut() {
            if let Some(presence) = (member.peer.presence.as_mut()).filter(|p| p.path == path) {
                if presence.rev == before {
                    advance(presence, before_len, &changed, rev);
                } else {
                    bring_up(presence, &doc.authority);
                }
            }
        }
        // The selection is in the sender's text: its changes on the text at
        // `base`, which the concurrent changes, moved past them, bring to
        // the room's.
        let presence = selection.map(|selection| {
            let mut presence = Presence {
                path: path.to_path_buf(),
                ..selection
            };
            let concurrent: Vec<&ChangeSet> = rebased.concurrent.iter().collect();
            advance(&mut presence, rebased.len, &concurrent, rev);
            presence
        });
        self.send(
            me,
            RoomEvent::Acked {
                path: path.to_path_buf(),
                rev,
                check,
            },
        );
        for id in others {
            for applied in &applied {
                self.send(
                    id,
                    RoomEvent::Changed {
                        path: path.to_path_buf(),
                        rev: applied.rev,
                        by: me,
                        changes: applied.changes.clone(),
                        check: applied.check,
                    },
                );
            }
        }
        if let Some(presence) = presence {
            self.share_presence(me, presence);
        }
    }

    fn presence(&mut self, me: PeerId, mut presence: Presence) {
        if let Some(doc) = self.docs.get(&presence.path) {
            bring_up(&mut presence, &doc.authority);
        }
        self.share_presence(me, presence);
    }

    /// Stores `presence` as `me`'s and tells the others.
    fn share_presence(&mut self, me: PeerId, presence: Presence) {
        if let Some(member) = self.members.get_mut(&me) {
            member.peer.presence = Some(presence.clone());
        }
        self.send_others(me, &RoomEvent::Presence { peer: me, presence });
    }

    fn saved(&mut self, me: PeerId, path: &Path, rev: u64, stamp: DiskStamp) {
        let Some(doc) = self.docs.get(path) else {
            return;
        };
        let others: Vec<PeerId> = (doc.open.iter().copied()).filter(|id| *id != me).collect();
        for id in others {
            self.send(
                id,
                RoomEvent::Saved {
                    path: path.to_path_buf(),
                    rev,
                    by: me,
                    stamp,
                },
            );
        }
    }
}

/// A participant's changes against revision `base`, moved past the
/// changes the authority applied since, as [`Authority::receive`] moves
/// them.
struct Rebased {
    /// The changes, each in the coordinates of the authority's text with
    /// the ones before it applied.
    changes: Vec<ChangeSet>,
    /// The changes applied since `base`, moved past the participant's: they
    /// take its text to the authority's once these apply.
    concurrent: Vec<ChangeSet>,
    /// The length of the participant's text, with its changes.
    len: usize,
}

/// `changes`, made against revision `base`, rebased onto `authority`'s
/// text, or why it can't take them. Their ranges are checked against the
/// text they were made for before anything else is done with them.
fn rebase(authority: &Authority, base: u64, changes: Vec<ChangeSet>) -> Result<Rebased, Refused> {
    let (mut len, mut concurrent) = history_since(authority, base).ok_or(Refused::Stale)?;
    let changes = (changes.into_iter())
        .map(|mut change| {
            if !change.within(len) {
                return Err(Refused::Invalid);
            }
            len = change.len_after(len);
            for theirs in &mut concurrent {
                let (theirs_after, change_after) = transform(theirs, &change);
                *theirs = theirs_after;
                change = change_after;
            }
            Ok(change)
        })
        .collect::<Result<_, _>>()?;
    Ok(Rebased {
        changes,
        concurrent,
        len,
    })
}

/// The length of `authority`'s text at revision `rev`, and the changes
/// since, if its history reaches back to it.
fn history_since(authority: &Authority, rev: u64) -> Option<(usize, Vec<ChangeSet>)> {
    let changes: Vec<ChangeSet> = (authority.changes_since(rev)?.into_iter())
        .map(|(_, change)| change)
        .collect();
    let len = (changes.iter().rev()).fold(authority.text().len(), |len, change| {
        len + change.deleted_len() - change.inserted_len()
    });
    Some((len, changes))
}

/// Moves `presence`'s offsets to `authority`'s current revision. Offsets
/// at a revision outside its history are dropped, keeping the line hint.
fn bring_up(presence: &mut Presence, authority: &Authority) {
    match history_since(authority, presence.rev) {
        Some((len, changes)) => {
            let changes: Vec<&ChangeSet> = changes.iter().collect();
            advance(presence, len, &changes, authority.rev());
        }
        None => {
            presence.selections.clear();
            presence.rev = authority.rev();
        }
    }
}

/// Moves `presence`'s offsets, in a text `len` bytes long, through
/// `changes` to revision `rev`, staying before text inserted at them. An
/// offset past the text drops them all, keeping the line hint.
fn advance(presence: &mut Presence, len: usize, changes: &[&ChangeSet], rev: u64) {
    if (presence.selections.iter()).any(|&(anchor, head)| anchor.max(head) > len) {
        presence.selections.clear();
    }
    let map = |offset| {
        (changes.iter()).fold(offset, |offset, change| {
            change.map_offset(offset, Bias::Left)
        })
    };
    for (anchor, head) in &mut presence.selections {
        (*anchor, *head) = (map(*anchor), map(*head));
    }
    presence.rev = rev;
}

/// One participant's events not yet read, which the room adds to without
/// waiting and a relay thread hands to the participant's subscription.
struct Outbox {
    queue: Mutex<Queue>,
    ready: Condvar,
    limit: usize,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<(RoomEvent, usize)>,
    bytes: usize,
    /// Nothing more is added; the relay stops once `events` is empty.
    ended: bool,
}

impl Outbox {
    fn new(limit: usize) -> Self {
        Self {
            queue: Mutex::default(),
            ready: Condvar::new(),
            limit,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `event`. `false` if that would take the queue past its limit:
    /// what's queued is discarded for [`EndReason::FellBehind`], and the
    /// participant has to be removed.
    fn push(&self, event: RoomEvent) -> bool {
        let mut queue = self.lock();
        if queue.ended {
            return true;
        }
        let size = cost(&event);
        let fits = queue.bytes + size <= self.limit;
        if fits {
            queue.bytes += size;
            queue.events.push_back((event, size));
        } else {
            queue.events.clear();
            queue.bytes = EVENT_COST;
            (queue.events).push_back((RoomEvent::Ended(EndReason::FellBehind), EVENT_COST));
            queue.ended = true;
        }
        self.ready.notify_all();
        fits
    }

    /// Ends the queue: after what's queued and `Ended(reason)`, or at once
    /// if there's no reason to give.
    fn end(&self, reason: Option<EndReason>) {
        let mut queue = self.lock();
        if queue.ended {
            return;
        }
        queue.ended = true;
        match reason {
            Some(reason) => {
                queue.bytes += EVENT_COST;
                (queue.events).push_back((RoomEvent::Ended(reason), EVENT_COST));
            }
            None => {
                queue.events.clear();
                queue.bytes = 0;
            }
        }
        self.ready.notify_all();
    }

    /// The next event, waiting for it; `None` once the queue has ended and
    /// is empty.
    fn next(&self) -> Option<RoomEvent> {
        let mut queue = self.lock();
        loop {
            if let Some((event, size)) = queue.events.pop_front() {
                queue.bytes -= size;
                return Some(event);
            }
            if queue.ended {
                return None;
            }
            queue = (self.ready.wait(queue)).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// What `event` counts for in a queue: the text it carries plus
/// [`EVENT_COST`].
fn cost(event: &RoomEvent) -> usize {
    EVENT_COST
        + match event {
            RoomEvent::Opened {
                text: Some(text), ..
            } => text.len(),
            RoomEvent::Changed { changes, .. } => changes.inserted_len(),
            _ => 0,
        }
}
