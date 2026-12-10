//! Channel 6: the daemon's pairing rooms (live pairing § 2.2, § 2.4). A
//! `Join` is a `RoomHost::join` session, its events streamed to the client
//! until it cancels or the link goes, which leaves the room. The other ops
//! are the session's `RoomOps`, each ended at once: what comes of them
//! arrives on the join stream.
//!
//! A link acts only for participants it joined, so the table of them is
//! the link's. Its ops apply one at a time in the order they came, an
//! `Open` once its text is in, so a `Close` never overtakes the `Open`
//! before it, and one the client cancelled before its turn never applies.
//! The text is read on a thread of the `Open`'s own as it comes, as an fs
//! write's bytes are, so it never waits unread holding the channel's
//! credit; an `Open` refused before its text is all in ends there and then.
//!
//! An op naming a path, a name or a presence over the protocol's limits is
//! refused, so each peer fits a frame. A `Joined` whose peers don't, or a
//! `Changed` whose edits don't, goes in as many frames as it takes.
//!
//! The join stream's sends wait for the client's credit on the join's own
//! thread, never under the room's lock: the room queues each participant's
//! events (fe-collab's `LocalRooms`), so a client that stops reading holds
//! up only its own stream, until the room ends it with `FellBehind`.

use super::pool::Pool;
use super::pump::{Mailbox, Pumped, pump};
use super::{Failed, absolute, batched, end_with, go_on, invalid, io_failure, on_a_thread, upload};
use crate::convert;
use fe_collab::{MAX_TEXT, PeerId, Presence, RoomEvent, RoomHost, RoomOps};
use fe_remote_proto::{
    CHUNK, CollabEvent, CollabOp, Incoming, IoError, IoKind, MAX_NAME, MAX_PATH, MAX_SELECTIONS,
    MuxError, PathBytes, Status, Stream, WireChange, WirePresence, encoded_len,
};
use fe_text::Text;
use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

/// One link's side of the rooms.
pub(super) struct Service {
    /// The daemon's rooms, shared by every session.
    rooms: Arc<dyn RoomHost>,
    joined: Arc<Joined>,
    /// Applies this link's ops one at a time, in order.
    ops: Pool,
}

/// The participants a link joined, by id: only their ops are taken from
/// it.
#[derive(Default)]
struct Joined(Mutex<HashMap<PeerId, Arc<dyn RoomOps>>>);

impl Joined {
    fn table(&self) -> std::sync::MutexGuard<'_, HashMap<PeerId, Arc<dyn RoomOps>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Participant `me`'s ops, if this link joined it and it hasn't left.
    fn ops(&self, me: u64) -> io::Result<Arc<dyn RoomOps>> {
        self.table().get(&me).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("participant {me} isn't in a room on this link"),
            )
        })
    }
}

impl Service {
    pub(super) fn new(rooms: Arc<dyn RoomHost>) -> Service {
        Service {
            rooms,
            joined: Arc::default(),
            ops: Pool::new("collab-ops", 1),
        }
    }

    pub(super) fn serve(&self, incoming: Incoming) {
        let op = match incoming.op::<CollabOp>() {
            Ok(op) => op,
            Err(e) => {
                let _ = incoming.stream.end(Status::Error(IoError {
                    kind: IoKind::InvalidData,
                    message: e.to_string(),
                }));
                return;
            }
        };
        match op {
            CollabOp::Join { root, name } => {
                let rooms = self.rooms.clone();
                let joined = self.joined.clone();
                on_a_thread("collab-join", incoming, move |incoming| {
                    join(&*rooms, &joined, &root, &name, incoming.stream);
                });
            }
            CollabOp::Open {
                me,
                path,
                since,
                len,
            } => {
                // The path and text, with the stream to end.
                let (text_tx, text_rx) = mpsc::sync_channel(1);
                let joined = self.joined.clone();
                on_a_thread("collab-upload", incoming, move |incoming| {
                    let mut stream = incoming.stream;
                    let text = joined.ops(me).map_err(Failed::Io).and_then(|_| {
                        let path = host_path(&path)?;
                        Ok((path, take_text(&mut stream, len)?))
                    });
                    match text {
                        Ok(text) => {
                            let _ = text_tx.send((stream, text));
                        }
                        // Ended now, giving back the credit of any text
                        // still coming: its turn finds nothing to apply.
                        Err(e) => end_with(&stream, Err(e)),
                    }
                });
                let joined = self.joined.clone();
                self.apply(move || {
                    // Gone when the upload failed, or its thread didn't
                    // start: either ended it.
                    let Ok((stream, (path, text))) = text_rx.recv() else {
                        return;
                    };
                    let opened = go_on(&stream)
                        .and_then(|()| Ok(joined.ops(me)?.open(&path, &text, since)?));
                    end_with(&stream, opened);
                });
            }
            op => {
                let joined = self.joined.clone();
                let stream = incoming.stream;
                self.apply(move || {
                    let acted = go_on(&stream).and_then(|()| Ok(act(&joined, op)?));
                    end_with(&stream, acted);
                });
            }
        }
    }

    /// Runs `job` once this link's ops before it have applied.
    fn apply(&self, job: impl FnOnce() + Send + 'static) {
        if let Err(job) = self.ops.run(Box::new(job)) {
            // No worker could start: apply it here rather than not at all.
            job();
        }
    }
}

/// Joins the room on `root` and streams the session's events on `reply`
/// until it ends, the client cancels or the link goes. Then the session
/// is dropped, which leaves the room.
fn join(rooms: &dyn RoomHost, joined: &Joined, root: &PathBytes, name: &str, mut reply: Stream) {
    let session = match (check_len("a name", name.len(), MAX_NAME))
        .and_then(|()| host_path(root))
        .and_then(|root| rooms.join(&root, name))
    {
        Ok(session) => session,
        Err(e) => {
            let _ = reply.end(io_failure(&e));
            return;
        }
    };
    let me = session.me;
    joined.table().insert(me, session.ops);
    let (events, source) = session.events.into_parts();
    let mailbox = Mailbox::<RoomEvent, ()>::new();
    let forwarding = mailbox.clone();
    let started = std::thread::Builder::new()
        .name("collab-forward".into())
        .spawn(move || {
            while let Ok(event) = events.recv() {
                if !forwarding.put(vec![event]) {
                    return;
                }
            }
            forwarding.end(None);
        });
    let pumped = match started {
        Ok(_) => pump(
            &mut reply,
            &mailbox,
            |reply, events| {
                (events.into_iter()).try_for_each(|event| send_event(reply, me, &event))
            },
            // The session ended: its `Ended` has gone. Its ops are
            // refused from before the client sees the stream end.
            |_, _| {
                joined.table().remove(&me);
                Status::Ok
            },
        ),
        Err(e) => {
            let _ = reply.end(io_failure(&e));
            Pumped::Ended
        }
    };
    joined.table().remove(&me);
    // Leaves the room, which ends the forwarder's wait.
    drop(source);
    if pumped == Pumped::Stopped {
        let _ = reply.end(Status::Cancelled);
    }
}

/// Sends `event` as its wire form, in as many frames as it takes: a
/// `Joined`'s peers or a `Changed`'s edits split to fit them, an `Opened`'s
/// text after it in chunks.
fn send_event(reply: &Stream, me: PeerId, event: &RoomEvent) -> Result<(), MuxError> {
    match convert::collab_event(event, me) {
        CollabEvent::Joined { me, peers, .. } => send_split(
            reply,
            peers,
            |peers, more| CollabEvent::Joined { me, peers, more },
            CollabEvent::MorePeers,
        )?,
        CollabEvent::Changed {
            path,
            rev,
            by,
            changes,
            check,
            ..
        } => send_split(
            reply,
            changes.edits,
            |edits, more| CollabEvent::Changed {
                path: path.clone(),
                rev,
                by,
                changes: WireChange { edits },
                check,
                more,
            },
            |edits| CollabEvent::MoreEdits(WireChange { edits }),
        )?,
        event => reply.send(&event)?,
    }
    if let RoomEvent::Opened {
        text: Some(text), ..
    } = event
    {
        send_text(reply, text)?;
    }
    Ok(())
}

/// `items` in the body `first` makes of as many of them as fit a frame,
/// told how many bodies `rest` makes of the others right after it.
fn send_split<X: Serialize>(
    reply: &Stream,
    items: Vec<X>,
    first: impl Fn(Vec<X>, u32) -> CollabEvent,
    rest: impl Fn(Vec<X>) -> CollabEvent,
) -> Result<(), MuxError> {
    // `first`'s framing is the larger, so each batch is cut to fit it.
    let base = encoded_len(&first(Vec::new(), u32::MAX))?;
    let mut batches = Vec::new();
    batched(items, base, usize::MAX, |batch| {
        batches.push(batch);
        Ok(())
    })?;
    let mut batches = batches.into_iter();
    let head = batches.next().unwrap_or_default();
    // A room has at most 256 peers, and a revision at most `MAX_TEXT`'s
    // worth of edits: a few hundred frames.
    let more = u32::try_from(batches.len()).expect("an event fits fewer than 2^32 frames");
    reply.send(&first(head, more))?;
    batches.try_for_each(|batch| reply.send(&rest(batch)))
}

/// `text` as `OpenedText` chunks of [`CHUNK`] bytes, the last fewer.
fn send_text(reply: &Stream, text: &Text) -> Result<(), MuxError> {
    let mut chunk = Vec::with_capacity(CHUNK.min(text.len()));
    for piece in text.chunks() {
        let mut piece = piece.as_bytes();
        while !piece.is_empty() {
            let take = piece.len().min(CHUNK - chunk.len());
            chunk.extend_from_slice(&piece[..take]);
            piece = &piece[take..];
            if chunk.len() == CHUNK {
                reply.send(&CollabEvent::OpenedText(std::mem::take(&mut chunk)))?;
            }
        }
    }
    if !chunk.is_empty() {
        reply.send(&CollabEvent::OpenedText(chunk))?;
    }
    Ok(())
}

/// The `len` bytes of text an `Open` uploads after it: UTF-8 in `\n` line
/// endings, as a buffer holds it, and no larger than a room shares.
fn take_text(stream: &mut Stream, len: u64) -> Result<Text, Failed> {
    if len > MAX_TEXT as u64 {
        return Err(Failed::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a text of {len} bytes is larger than a room shares ({MAX_TEXT})"),
        )));
    }
    let bytes = upload(stream, len, |data| match data {
        CollabEvent::OpenedText(chunk) => Some(chunk),
        _ => None,
    })?;
    let text = String::from_utf8(bytes).map_err(|e| invalid(format!("a text isn't UTF-8: {e}")))?;
    if text.contains('\r') {
        return Err(invalid("a text has a \\r: a room's are in \\n line endings".into()).into());
    }
    Ok(Text::new(&text))
}

/// Refuses a `what` of `len` bytes or items over `most`.
fn check_len(what: &str, len: usize, most: usize) -> io::Result<()> {
    if len > most {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{what} of {len} is over the {most} a room takes"),
        ));
    }
    Ok(())
}

/// `path` on this host: absolute, and no longer than [`MAX_PATH`].
fn host_path(path: &PathBytes) -> io::Result<PathBuf> {
    check_len("a path", path.0.len(), MAX_PATH)?;
    absolute(path)
}

/// `presence` as the room takes it: no more than [`MAX_SELECTIONS`], in a
/// path no longer than [`MAX_PATH`].
fn host_presence(presence: &WirePresence) -> io::Result<Presence> {
    check_len("a path", presence.path.0.len(), MAX_PATH)?;
    check_len("a presence", presence.selections.len(), MAX_SELECTIONS)?;
    convert::host_presence(presence)
}

/// Applies an op that isn't a `Join` or an `Open`.
fn act(joined: &Joined, op: CollabOp) -> io::Result<()> {
    match op {
        CollabOp::Join { .. } | CollabOp::Open { .. } => unreachable!("served on their own"),
        CollabOp::Close { me, path } => joined.ops(me)?.close(&host_path(&path)?),
        CollabOp::Push {
            me,
            path,
            base,
            changes,
            selection,
        } => {
            let ops = joined.ops(me)?;
            let changes = (changes.iter())
                .map(convert::host_change)
                .collect::<io::Result<_>>()?;
            let selection = selection.as_ref().map(host_presence).transpose()?;
            ops.push(&host_path(&path)?, base, changes, selection)
        }
        CollabOp::Presence { me, presence } => {
            let ops = joined.ops(me)?;
            ops.presence(host_presence(&presence)?)
        }
        CollabOp::Saved {
            me,
            path,
            rev,
            stamp,
        } => {
            let ops = joined.ops(me)?;
            ops.saved(&host_path(&path)?, rev, convert::host_stamp(&stamp)?)
        }
    }
}
