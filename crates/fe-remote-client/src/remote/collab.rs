//! [`RoomHost`] over channel 6: a `Join` request that stays open, each of
//! its `Data` frames part of a [`RoomEvent`] for this participant, and a
//! request per [`RoomOps`] call (live pairing § 2.2).
//!
//! `join` returns once the server's `Joined` has come. A thread then feeds
//! the session's events until the session is dropped, which cancels the
//! request and so leaves the room. When the link drops, the thread
//! delivers [`EndReason::Lost`], joins again on the next connection as a
//! new participant and delivers [`RoomEvent::Rejoined`]. Ops called
//! meanwhile fail with [`LinkError::Lost`](super::LinkError::Lost) and are
//! not queued.
//!
//! The events are handed over one at a time, so a participant that stops
//! reading stops the thread taking frames: the channel's credit runs out,
//! and the host's room queues up to its limit and ends the participant with
//! [`EndReason::FellBehind`], as it does a local one. What waits on this
//! side is one event and a channel window of frames.

use super::conn::{Attempt, Conn, Failed, Retry};
use super::fs::{ended, request, upload};
use super::{RemoteHost, Wakeup, wire};
use fe_collab::{
    ChangeSet, DropReason, EndReason, MAX_TEXT, Peer, PeerId, Presence, RoomEvent, RoomHost,
    RoomOps, RoomSession,
};
use fe_host::{DiskStamp, Subscription};
use fe_remote_proto::{self as proto, CollabEvent, CollabOp, Event, Status, Stream, chan};
use fe_text::Text;
use std::io;
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

impl RoomHost for RemoteHost {
    fn join(&self, root: &Path, name: &str) -> io::Result<RoomSession> {
        let op = CollabOp::Join {
            root: wire::bytes(root),
            name: name.to_owned(),
        };
        let wake = Arc::new(Wakeup::default());
        let (joined, attempt) = self
            .conn
            .run_on(Retry::Once, |attempt| start(attempt, &op, &wake))?;
        // A rendezvous: nothing queues here (the module's docs).
        let (tx, rx) = mpsc::sync_channel(0);
        let me = joined.me;
        let first = RoomEvent::Joined {
            peers: joined.peers,
        };
        let seat = Arc::new(Mutex::new(Seat {
            generation: attempt.generation,
            me,
        }));
        let room = Room {
            conn: self.conn.clone(),
            op,
            attempt,
            stream: joined.stream,
            assembly: Assembly::default(),
            seat: seat.clone(),
            tx,
            wake: wake.clone(),
        };
        std::thread::Builder::new()
            .name("remote-collab".into())
            .spawn(move || room.forward(first))?;
        Ok(RoomSession {
            me,
            events: Subscription::new(rx, Leave(wake)),
            ops: Arc::new(Ops {
                conn: self.conn.clone(),
                seat,
            }),
        })
    }
}

/// A join that the server has answered.
struct Joined {
    stream: Stream,
    me: PeerId,
    peers: Vec<Peer>,
}

/// Sends the join and waits for the server's `Joined`, unless `wake` is
/// stopped first, which cancels the request.
fn start(attempt: &Attempt, op: &CollabOp, wake: &Arc<Wakeup>) -> Result<Joined, Failed> {
    let waker = Waker::from(wake.clone());
    let mut cx = Context::from_waker(&waker);
    let mut stream = request(attempt.mux(), chan::COLLAB, op)?;
    let mut assembly = Assembly::default();
    let mut me = None;
    loop {
        if wake.stopped() {
            return Err(Failed::Io(io::ErrorKind::Interrupted.into()));
        }
        let next = match stream.poll_recv(&mut cx) {
            Poll::Ready(next) => next,
            Poll::Pending => {
                wake.wait(None);
                continue;
            }
        };
        match next {
            Some(Event::Data(bytes)) => {
                let body: CollabEvent = stream.decode(&bytes).map_err(wire::invalid)?;
                if let CollabEvent::Joined { me: id, .. } = &body {
                    me = Some(*id);
                }
                match (assembly.take(body)?, me) {
                    (Some(RoomEvent::Joined { peers }), Some(me)) => {
                        return Ok(Joined { stream, me, peers });
                    }
                    (None, Some(_)) => {}
                    _ => return Err(wire::invalid("a join answered with no `Joined`").into()),
                }
            }
            Some(Event::End(status)) => {
                ended(status)?;
                return Err(wire::invalid("a join ended as it started").into());
            }
            None => return Err(Failed::Lost),
        }
    }
}

/// A session's events' source: dropping it stops the forwarding thread,
/// which drops the request, cancelling it.
struct Leave(Arc<Wakeup>);

impl Drop for Leave {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Which participant the session is now, and on which connection.
#[derive(Clone, Copy)]
struct Seat {
    generation: u64,
    me: PeerId,
}

fn lock(seat: &Mutex<Seat>) -> MutexGuard<'_, Seat> {
    seat.lock().unwrap_or_else(|e| e.into_inner())
}

/// One session's forwarding thread.
struct Room {
    conn: Conn,
    op: CollabOp,
    attempt: Attempt,
    stream: Stream,
    assembly: Assembly,
    seat: Arc<Mutex<Seat>>,
    tx: SyncSender<RoomEvent>,
    wake: Arc<Wakeup>,
}

impl Room {
    /// Delivers `first`, the `Joined`, and what follows it.
    fn forward(mut self, first: RoomEvent) {
        if self.tx.send(first).is_err() {
            return;
        }
        let waker = Waker::from(self.wake.clone());
        let mut cx = Context::from_waker(&waker);
        while !self.wake.stopped() {
            match self.stream.poll_recv(&mut cx) {
                Poll::Pending => self.wake.wait(None),
                Poll::Ready(Some(Event::Data(bytes))) => {
                    let Ok(body) = self.stream.decode::<CollabEvent>(&bytes) else {
                        return;
                    };
                    let Ok(event) = self.assembly.take(body) else {
                        return;
                    };
                    let Some(event) = event else {
                        continue;
                    };
                    // Nothing follows the room's `Ended`, a lost link
                    // included: there is no joining again.
                    let ended = matches!(event, RoomEvent::Ended(_));
                    if self.tx.send(event).is_err() || ended {
                        return;
                    }
                }
                Poll::Ready(Some(Event::End(Status::LinkLost)) | None) => {
                    if !self.rejoin() {
                        return;
                    }
                }
                // The host failed or cancelled the join: nothing more
                // comes.
                Poll::Ready(Some(Event::End(_))) => return,
            }
        }
    }

    /// Says the session is out of the room, and joins again on the next
    /// connection: false if there's none, or the host refuses.
    fn rejoin(&mut self) -> bool {
        if self.tx.send(RoomEvent::Ended(EndReason::Lost)).is_err() {
            return false;
        }
        // What the lost link cut short never comes.
        self.assembly = Assembly::default();
        loop {
            let wake = self.wake.clone();
            let next = self.conn.next_unless(&self.attempt, || wake.stopped());
            let Ok(Some(next)) = next else {
                return false;
            };
            self.attempt = next;
            match start(&self.attempt, &self.op, &self.wake) {
                Ok(Joined { stream, me, peers }) => {
                    self.stream = stream;
                    // Before the event, so ops it prompts go through.
                    *lock(&self.seat) = Seat {
                        generation: self.attempt.generation,
                        me,
                    };
                    return self.tx.send(RoomEvent::Rejoined { me, peers }).is_ok();
                }
                Err(Failed::Lost) => {}
                Err(Failed::Io(_)) => return false,
            }
        }
    }
}

/// The event whose frames are still coming.
#[derive(Default)]
enum Assembly {
    #[default]
    Idle,
    Joined {
        peers: Vec<Peer>,
        more: u32,
    },
    Changed {
        event: RoomEvent,
        edits: proto::WireChange,
        more: u32,
    },
    Opened {
        path: proto::PathBytes,
        rev: u64,
        len: usize,
        text: Vec<u8>,
    },
}

impl Assembly {
    /// Takes the next frame's body: the event it completes, if it does.
    fn take(&mut self, body: CollabEvent) -> io::Result<Option<RoomEvent>> {
        use CollabEvent as W;
        match (std::mem::take(self), body) {
            (Self::Idle, body) => self.first(body),
            (Self::Joined { mut peers, more }, W::MorePeers(batch)) => {
                for p in &batch {
                    peers.push(peer(p)?);
                }
                Ok(self.joined(peers, more - 1))
            }
            (
                Self::Changed {
                    event,
                    mut edits,
                    more,
                },
                W::MoreEdits(batch),
            ) => {
                edits.edits.extend(batch.edits);
                self.changed(event, edits, more - 1)
            }
            (
                Self::Opened {
                    path,
                    rev,
                    len,
                    mut text,
                },
                W::OpenedText(chunk),
            ) if chunk.len() <= len - text.len() => {
                text.extend_from_slice(&chunk);
                self.opened(path, rev, len, text)
            }
            (_, body) => Err(wire::invalid(format_args!("unexpected {body:?}"))),
        }
    }

    /// [`Assembly::take`] for an event's first frame.
    fn first(&mut self, body: CollabEvent) -> io::Result<Option<RoomEvent>> {
        use CollabEvent as W;
        Ok(Some(match body {
            W::Joined { peers, more, .. } => {
                let peers = peers.iter().map(peer).collect::<io::Result<_>>()?;
                return Ok(self.joined(peers, more));
            }
            W::Changed {
                path,
                rev,
                by,
                changes,
                check,
                more,
            } => {
                let event = RoomEvent::Changed {
                    path: wire::path(&path),
                    rev,
                    by,
                    changes: ChangeSet::default(),
                    check,
                };
                return self.changed(event, changes, more);
            }
            W::Opened {
                path,
                rev,
                len: Some(len),
            } => {
                let len = usize::try_from(len)
                    .ok()
                    .filter(|len| *len <= MAX_TEXT)
                    .ok_or_else(|| wire::invalid(format_args!("a text of {len} bytes")))?;
                return self.opened(path, rev, len, Vec::new());
            }
            W::Opened {
                path,
                rev,
                len: None,
            } => RoomEvent::Opened {
                path: wire::path(&path),
                rev,
                text: None,
            },
            W::PeerJoined(joined) => RoomEvent::PeerJoined(peer(&joined)?),
            W::PeerLeft(id) => RoomEvent::PeerLeft(id),
            W::Acked { path, rev, check } => RoomEvent::Acked {
                path: wire::path(&path),
                rev,
                check,
            },
            W::Presence { peer, presence: p } => RoomEvent::Presence {
                peer,
                presence: presence(&p)?,
            },
            W::Saved {
                path,
                rev,
                by,
                stamp,
            } => RoomEvent::Saved {
                path: wire::path(&path),
                rev,
                by,
                stamp: wire::host_stamp(&stamp)?,
            },
            W::Dropped { path, reason } => RoomEvent::Dropped {
                path: wire::path(&path),
                reason: match reason {
                    proto::DropReason::Stale => DropReason::Stale,
                    proto::DropReason::Invalid => DropReason::Invalid,
                    proto::DropReason::TooLarge => DropReason::TooLarge,
                    proto::DropReason::NotUnderRoot => DropReason::NotUnderRoot,
                },
            },
            W::Ended(reason) => RoomEvent::Ended(match reason {
                proto::EndReason::FellBehind => EndReason::FellBehind,
                proto::EndReason::Closed => EndReason::Closed,
            }),
            body @ (W::MorePeers(_) | W::MoreEdits(_) | W::OpenedText(_)) => {
                return Err(wire::invalid(format_args!("unexpected {body:?}")));
            }
        }))
    }

    fn joined(&mut self, peers: Vec<Peer>, more: u32) -> Option<RoomEvent> {
        if more == 0 {
            return Some(RoomEvent::Joined { peers });
        }
        *self = Self::Joined { peers, more };
        None
    }

    /// `event` is a `Changed` whose changes are `edits`, once all are in.
    fn changed(
        &mut self,
        mut event: RoomEvent,
        edits: proto::WireChange,
        more: u32,
    ) -> io::Result<Option<RoomEvent>> {
        if more > 0 {
            *self = Self::Changed { event, edits, more };
            return Ok(None);
        }
        if let RoomEvent::Changed { changes, .. } = &mut event {
            *changes = change(&edits)?;
        }
        Ok(Some(event))
    }

    fn opened(
        &mut self,
        path: proto::PathBytes,
        rev: u64,
        len: usize,
        text: Vec<u8>,
    ) -> io::Result<Option<RoomEvent>> {
        if text.len() < len {
            *self = Self::Opened {
                path,
                rev,
                len,
                text,
            };
            return Ok(None);
        }
        let text = String::from_utf8(text).map_err(wire::invalid)?;
        Ok(Some(RoomEvent::Opened {
            path: wire::path(&path),
            rev,
            text: Some(Text::new(&text)),
        }))
    }
}

/// A session's [`RoomOps`].
struct Ops {
    conn: Conn,
    seat: Arc<Mutex<Seat>>,
}

impl Ops {
    /// Sends the op `op` makes for this participant, then `text` if it
    /// announces one, and waits for its end.
    fn call(&self, op: impl FnOnce(PeerId) -> CollabOp, text: Option<&str>) -> io::Result<()> {
        let seat = *lock(&self.seat);
        let op = op(seat.me);
        let call = |attempt: &Attempt| {
            // A connection the session hasn't joined on yet.
            if attempt.generation != seat.generation {
                return Err(Failed::Lost);
            }
            let mut stream = request(attempt.mux(), chan::COLLAB, &op)?;
            if let Some(text) = text {
                upload(&stream, text.as_bytes(), CollabEvent::OpenedText)?;
            }
            match stream.recv() {
                Some(Event::End(status)) => ended(status),
                Some(Event::Data(_)) => Err(wire::invalid("a room op answered with data").into()),
                None => Err(Failed::Lost),
            }
        };
        self.conn.run_on(Retry::Never, call).map(|_| ())
    }
}

impl RoomOps for Ops {
    fn open(&self, path: &Path, text: &Text, since: Option<u64>) -> io::Result<()> {
        let text = text.to_string();
        let op = |me| CollabOp::Open {
            me,
            path: wire::bytes(path),
            since,
            len: text.len() as u64,
        };
        self.call(op, Some(&text))
    }

    fn close(&self, path: &Path) -> io::Result<()> {
        let path = wire::bytes(path);
        self.call(|me| CollabOp::Close { me, path }, None)
    }

    fn push(
        &self,
        path: &Path,
        base: u64,
        changes: Vec<ChangeSet>,
        selection: Option<Presence>,
    ) -> io::Result<()> {
        let op = |me| CollabOp::Push {
            me,
            path: wire::bytes(path),
            base,
            changes: changes.iter().map(wire_change).collect(),
            selection: selection.as_ref().map(wire_presence),
        };
        self.call(op, None)
    }

    fn presence(&self, presence: Presence) -> io::Result<()> {
        let presence = wire_presence(&presence);
        self.call(|me| CollabOp::Presence { me, presence }, None)
    }

    fn saved(&self, path: &Path, rev: u64, stamp: DiskStamp) -> io::Result<()> {
        let op = |me| CollabOp::Saved {
            me,
            path: wire::bytes(path),
            rev,
            stamp: wire::stamp(&stamp),
        };
        self.call(op, None)
    }
}

/// A wire offset as one here.
fn offset(n: u64) -> io::Result<usize> {
    usize::try_from(n).map_err(|_| wire::invalid(format_args!("an offset {n}")))
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn wire_change(change: &ChangeSet) -> proto::WireChange {
    proto::WireChange {
        edits: (change.edits().iter())
            .map(|(range, text)| (wide(range.start), wide(range.end), text.to_string()))
            .collect(),
    }
}

fn change(change: &proto::WireChange) -> io::Result<ChangeSet> {
    let edits = (change.edits.iter())
        .map(|(start, end, text)| Ok((offset(*start)?..offset(*end)?, text.as_str().into())))
        .collect::<io::Result<_>>()?;
    Ok(ChangeSet::new(edits))
}

fn wire_presence(presence: &Presence) -> proto::WirePresence {
    proto::WirePresence {
        path: wire::bytes(&presence.path),
        rev: presence.rev,
        selections: (presence.selections.iter())
            .map(|&(anchor, head)| (wide(anchor), wide(head)))
            .collect(),
        line: presence.line,
        top_line: presence.top_line,
        active: presence.active,
    }
}

fn presence(presence: &proto::WirePresence) -> io::Result<Presence> {
    Ok(Presence {
        path: wire::path(&presence.path),
        rev: presence.rev,
        selections: (presence.selections.iter())
            .map(|&(anchor, head)| Ok((offset(anchor)?, offset(head)?)))
            .collect::<io::Result<_>>()?,
        line: presence.line,
        top_line: presence.top_line,
        active: presence.active,
    })
}

fn peer(peer: &proto::WirePeer) -> io::Result<Peer> {
    Ok(Peer {
        id: peer.id,
        name: peer.name.clone(),
        color: peer.color,
        presence: peer.presence.as_ref().map(presence).transpose()?,
    })
}
