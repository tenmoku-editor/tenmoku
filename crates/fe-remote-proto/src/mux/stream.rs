//! [`Stream`]: one conversation on the mux, a request or a dynamic
//! channel's byte stream, with both a blocking and a polling face.

use super::state::{Holder, Key, Out, Route, RouteKind, Shared, State, encode_end, held};
use super::{Event, Lost, MuxError};
use crate::resume::{Overflow, StreamEvent, StreamState, Waiting};
use crate::window::MAX_DATA;
use crate::{
    FrameError, HEADER, Header, IoError, IoKind, Kind, Status, StreamOffset, StreamResume, frame,
};
use serde::{Deserialize, Serialize};
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::task::{Context, Poll, Waker};

/// One request, from either end, or one dynamic channel's stream.
///
/// - A request this side made ([`crate::Mux::request`]): `recv` gives the
///   reply's `Data` and then its `End`. `send` uploads the bytes a request
///   such as `WriteAtomic` announces. `cancel` asks the peer to stop.
///   Dropped before its `End`, it cancels.
/// - A request the peer made ([`crate::Incoming`]): `send` the reply's
///   `Data`, then `end` it. `recv` gives the peer's uploads. Once the peer
///   cancels, `send` fails with [`MuxError::Cancelled`] and the request
///   should `end` with [`Status::Cancelled`]. Dropped without an `end`, it
///   ends with `Cancelled` if cancelled, else with an error.
/// - A stream ([`crate::Mux::stream`]): both ends `send` and `recv` bytes,
///   and each `end`s its own direction. `cancel` asks the peer to stop
///   sending. Dropped, it ends its direction and cancels the other.
///
/// Every `send` waits for the channel's credit (§ 2.4); `recv` returns
/// that credit as it hands data over. After a lost link, `recv` ends with
/// [`Status::LinkLost`] and `send` fails with [`MuxError::LinkLost`].
pub struct Stream {
    shared: Arc<Shared>,
    key: Key,
    kind: RouteKind,
    cv: Arc<Condvar>,
}

impl Stream {
    pub(super) fn new(shared: Arc<Shared>, key: Key, route: &Route) -> Stream {
        Stream {
            shared,
            key,
            kind: route.kind,
            cv: route.cv.clone(),
        }
    }

    pub fn chan(&self) -> u16 {
        self.key.0
    }

    /// The request id; 0 on a stream.
    pub fn id(&self) -> u32 {
        self.key.1
    }

    /// Decodes a `Data` body from this stream's channel.
    pub fn decode<'a, T: Deserialize<'a>>(&self, bytes: &'a [u8]) -> Result<T, FrameError> {
        let header = Header {
            kind: Kind::Data,
            chan: self.key.0,
            id: self.key.1,
            body_len: bytes.len(),
        };
        frame::body(&header, bytes)
    }

    /// The next event, waiting for one. `None` once the `End` has been
    /// taken, or on a reply, once the peer has nothing more to send.
    pub fn recv(&mut self) -> Option<Event> {
        let mut st = self.shared.lock();
        loop {
            if let Poll::Ready(ev) = self.take(&mut st) {
                return ev;
            }
            st.wait(&self.cv);
        }
    }

    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<Event>> {
        let mut st = self.shared.lock();
        let ready = self.take(&mut st);
        if ready.is_pending()
            && let Some(r) = st.routes.get_mut(&self.key)
        {
            r.waker = Some(cx.waker().clone());
        }
        ready
    }

    pub async fn recv_async(&mut self) -> Option<Event> {
        poll_fn(|cx| self.poll_recv(cx)).await
    }

    fn take(&self, st: &mut State) -> Poll<Option<Event>> {
        let Some(r) = st.routes.get_mut(&self.key) else {
            return Poll::Ready(None);
        };
        match r.inbox.pop_front() {
            Some(Event::Data(bytes)) => {
                self.shared.consumed(st, self.key.0, bytes.len(), false);
                Poll::Ready(Some(Event::Data(bytes)))
            }
            Some(Event::End(status)) => {
                // A request's end returns its channel's credit at once.
                self.shared.consumed(st, self.key.0, 0, true);
                Poll::Ready(Some(Event::End(status)))
            }
            None if r.closed_in => Poll::Ready(None),
            None => Poll::Pending,
        }
    }

    fn data_frame<T: Serialize + ?Sized>(&self, body: &T) -> Result<Vec<u8>, MuxError> {
        let frame = frame::encode(Kind::Data, self.key.0, self.key.1, body)?;
        Self::check_len(frame)
    }

    fn raw_frame(&self, bytes: &[u8]) -> Result<Vec<u8>, MuxError> {
        let frame = frame::encode_raw(Kind::Data, self.key.0, self.key.1, bytes)?;
        Self::check_len(frame)
    }

    fn check_len(frame: Vec<u8>) -> Result<Vec<u8>, MuxError> {
        let n = frame.len() - HEADER;
        if n > MAX_DATA {
            return Err(MuxError::TooLong(n));
        }
        Ok(frame)
    }

    /// Queues `frame` if the channel has the credit for it. False if it
    /// doesn't yet.
    fn push(&self, st: &mut State, frame: &mut Option<Vec<u8>>) -> Result<bool, MuxError> {
        self.shared.gone(st)?;
        st.routes
            .get(&self.key)
            .ok_or(MuxError::Ended)?
            .sendable()?;
        let Some(bytes) = frame.take() else {
            return Ok(true);
        };
        let n = (bytes.len() - HEADER) as u64;
        if n == 0 {
            // Nothing to carry, and the peer drops it: an empty write is
            // done.
            return Ok(true);
        }
        let sc = self.shared.send_chan(st, self.key.0);
        if sc.credit < n {
            *frame = Some(bytes);
            return Ok(false);
        }
        sc.credit -= n;
        let out = Out {
            kind: Kind::Data,
            id: self.key.1,
            credit: n,
            bytes,
        };
        self.shared.push(st, self.key.0, out);
        Ok(true)
    }

    fn send_frame(&self, frame: Vec<u8>) -> Result<(), MuxError> {
        let mut frame = Some(frame);
        let mut st = self.shared.lock();
        loop {
            if self.push(&mut st, &mut frame)? {
                return Ok(());
            }
            let cv = self.shared.send_chan(&mut st, self.key.0).cv.clone();
            st.wait(&cv);
        }
    }

    fn try_send_frame(&self, frame: Vec<u8>) -> Result<(), MuxError> {
        let mut st = self.shared.lock();
        if self.push(&mut st, &mut Some(frame))? {
            Ok(())
        } else {
            Err(MuxError::Full(self.key.0))
        }
    }

    async fn send_frame_async(&self, frame: Vec<u8>) -> Result<(), MuxError> {
        let mut frame = Some(frame);
        poll_fn(|cx| {
            let mut st = self.shared.lock();
            match self.push(&mut st, &mut frame) {
                Ok(true) => Poll::Ready(Ok(())),
                Ok(false) => {
                    let sc = self.shared.send_chan(&mut st, self.key.0);
                    super::state::register(&mut sc.wakers, cx);
                    Poll::Pending
                }
                Err(e) => Poll::Ready(Err(e)),
            }
        })
        .await
    }

    /// Sends `body` as a `Data` frame, waiting for credit.
    pub fn send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.send_frame(self.data_frame(body)?)
    }

    /// Sends `bytes` as an opaque `Data` body, waiting for credit.
    pub fn send_bytes(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.send_frame(self.raw_frame(bytes)?)
    }

    /// Sends `body` if the channel has the credit now, else
    /// [`MuxError::Full`].
    pub fn try_send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.try_send_frame(self.data_frame(body)?)
    }

    pub fn try_send_bytes(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.try_send_frame(self.raw_frame(bytes)?)
    }

    pub async fn send_async<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.send_frame_async(self.data_frame(body)?).await
    }

    pub async fn send_bytes_async(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.send_frame_async(self.raw_frame(bytes)?).await
    }

    /// Ends this side: a reply's `End`, or a stream's direction. The
    /// requester never ends its own request ([`MuxError::OwnRequest`]).
    pub fn end(&self, status: Status) -> Result<(), MuxError> {
        let bytes = encode_end(self.key, &status)?;
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        self.shared.gone(st)?;
        let r = st.routes.get_mut(&self.key).ok_or(MuxError::Ended)?;
        if r.kind == RouteKind::Call {
            return Err(MuxError::OwnRequest);
        }
        if r.closed_out {
            return Err(MuxError::Ended);
        }
        r.closed_out = true;
        if r.kind == RouteKind::Reply {
            // Uploads still in flight are credited back as they land.
            r.closed_in = true;
            r.wake(&mut st.wakes);
        }
        self.shared.end_frame(st, self.key, bytes);
        Ok(())
    }

    /// Asks the peer to stop sending. A request's reply then ends with
    /// [`Status::Cancelled`]; keep receiving to see it. The data still in
    /// flight is at most the channel's window, and a request not sent yet
    /// ends here and then. On a reply this does nothing: the peer's request
    /// is the peer's to cancel.
    pub fn cancel(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if self.shared.gone(st).is_err() {
            return;
        }
        let Some(r) = st.routes.get_mut(&self.key) else {
            return;
        };
        if r.kind == RouteKind::Reply || r.closed_in || r.cancel_sent {
            return;
        }
        if r.kind == RouteKind::Call {
            self.shared.cancel_call(st, self.key);
        } else {
            r.cancel_sent = true;
            self.shared
                .urgent_empty(st, Kind::Cancel, self.key.0, self.key.1);
        }
    }

    /// The peer cancelled: stop sending, and end with `Cancelled`.
    pub fn cancelled(&self) -> bool {
        let st = self.shared.lock();
        self.kind != RouteKind::Call && st.routes.get(&self.key).is_some_and(|r| r.stopped)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let lost = st.lost.is_some();
        let Some(r) = st.routes.get_mut(&self.key) else {
            return;
        };
        r.holder = Holder::Dropped;
        let leftover: usize = r
            .inbox
            .drain(..)
            .map(|ev| match ev {
                Event::Data(bytes) => bytes.len(),
                Event::End(_) => 0,
            })
            .sum();
        let mut end = None;
        let mut cancel = false;
        let mut cancel_call = false;
        if lost {
            r.closed_out = true;
        } else {
            match r.kind {
                RouteKind::Call => cancel_call = !r.closed_in && !r.cancel_sent,
                RouteKind::Reply => {
                    if !r.closed_out {
                        end = Some(if r.stopped {
                            Status::Cancelled
                        } else {
                            Status::Error(IoError {
                                kind: IoKind::Other,
                                message: "the request was dropped without an answer".into(),
                            })
                        });
                    }
                    r.closed_in = true;
                }
                RouteKind::Stream => {
                    if !r.closed_out {
                        end = Some(Status::Ok);
                    }
                    cancel = !r.closed_in && !r.cancel_sent;
                }
            }
            if end.is_some() {
                r.closed_out = true;
            }
            if cancel {
                r.cancel_sent = true;
            }
        }
        if let Some(status) = end {
            // These statuses are short: they always encode.
            let bytes = encode_end(self.key, &status).expect("a short status encodes");
            self.shared.end_frame(st, self.key, bytes);
        }
        if cancel {
            self.shared
                .urgent_empty(st, Kind::Cancel, self.key.0, self.key.1);
        }
        if cancel_call {
            self.shared.cancel_call(st, self.key);
        }
        self.shared.consumed(st, self.key.0, leftover, true);
        self.shared.retire_if_done(st, self.key);
        // The stream is gone: its stop signals' waits end.
        self.cv.notify_all();
    }
}

impl Stream {
    /// A handle another thread can wait on until this stream must stop
    /// sending ([`StopSignal::wait`]), without holding the stream: what
    /// relays its bytes to a socket watches it, so a cancel or a lost link
    /// reaches a socket whose reads and writes are blocked.
    pub fn stop_signal(&self) -> StopSignal {
        StopSignal {
            on: Watched::Route {
                shared: self.shared.clone(),
                key: self.key,
                cv: self.cv.clone(),
            },
            released: Arc::new(AtomicBool::new(false)),
            at_end: false,
        }
    }

    /// [`Stream::stop_signal`], which the peer's `End` stops too, whether or
    /// not it, and what came before it, has been received: for a stream
    /// whose peer ending its own direction is its hang-up, so one that isn't
    /// being read still sees it.
    pub fn hang_up_signal(&self) -> StopSignal {
        StopSignal {
            at_end: true,
            ..self.stop_signal()
        }
    }
}

/// See [`Stream::stop_signal`]. Clones share one release.
#[derive(Clone)]
pub struct StopSignal {
    on: Watched,
    released: Arc<AtomicBool>,
    /// The peer's `End` stops it too.
    at_end: bool,
}

/// What a [`StopSignal`] watches.
#[derive(Clone)]
enum Watched {
    /// A stream's route on one mux.
    Route {
        shared: Arc<Shared>,
        key: Key,
        cv: Arc<Condvar>,
    },
    /// A resumable stream's seat, which follows it across links: a lost
    /// link stops nothing.
    Seat(Arc<Seat>),
}

impl StopSignal {
    /// Waits until the stream's sender must stop: the peer cancelled, or
    /// the link is lost (not for a [`ResumableStream`], which outlives it),
    /// or the stream has been dropped, or, for a hang-up signal, the peer
    /// ended its direction. True then; false if [`StopSignal::release`]
    /// came first.
    pub fn wait(&self) -> bool {
        match &self.on {
            Watched::Route { shared, cv, .. } => {
                let mut st = shared.lock();
                loop {
                    if self.released.load(Ordering::SeqCst) {
                        return false;
                    }
                    if self.route_stopped(&st) {
                        return true;
                    }
                    st.wait(cv);
                }
            }
            Watched::Seat(seat) => {
                let mut s = seat.lock();
                loop {
                    if self.released.load(Ordering::SeqCst) {
                        return false;
                    }
                    if self.seat_stopped(&s) {
                        return true;
                    }
                    s = seat.cv.wait(s).unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// Whether the stream's sender must stop now.
    pub fn is_stopped(&self) -> bool {
        match &self.on {
            Watched::Route { shared, .. } => self.route_stopped(&shared.lock()),
            Watched::Seat(seat) => self.seat_stopped(&seat.lock()),
        }
    }

    fn route_stopped(&self, st: &State) -> bool {
        let Watched::Route { key, .. } = &self.on else {
            unreachable!("a route's signal");
        };
        st.lost.is_some()
            || (st.routes.get(key)).is_none_or(|r| {
                r.stopped || r.holder == Holder::Dropped || (self.at_end && r.closed_in)
            })
    }

    fn seat_stopped(&self, s: &SeatState) -> bool {
        s.stream.stopped || s.dropped || (self.at_end && s.peer_ended)
    }

    /// Ends every [`StopSignal::wait`], now and later, with false.
    pub fn release(&self) {
        // Under the lock, so a waiter between its look and its wait sees
        // the notify.
        match &self.on {
            Watched::Route { shared, cv, .. } => {
                let _st = shared.lock();
                self.released.store(true, Ordering::SeqCst);
                cv.notify_all();
            }
            Watched::Seat(seat) => {
                let _s = seat.lock();
                self.released.store(true, Ordering::SeqCst);
                seat.cv.notify_all();
            }
        }
    }
}

#[cfg(test)]
#[path = "stop_signal_tests.rs"]
mod stop_signal_tests;

impl std::fmt::Debug for StopSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let chan = match &self.on {
            Watched::Route { key, .. } => key.0,
            Watched::Seat(seat) => seat.chan,
        };
        f.debug_struct("StopSignal")
            .field("chan", &chan)
            .finish_non_exhaustive()
    }
}

/// A `Chunk` body, borrowed: it encodes as [`crate::Chunk`] does.
#[derive(Serialize)]
pub(super) struct ChunkRef<'a> {
    pub(super) offset: u64,
    #[serde(with = "serde_bytes")]
    pub(super) bytes: &'a [u8],
}

/// A resumable stream's place (D § 7): its state, which outlives any one
/// link, and the link it's on now, if any. Lock order: a mux's lock, then
/// a seat's; a seat's lock is never held while a mux's is taken.
pub(super) struct Seat {
    pub(super) chan: u16,
    state: Mutex<SeatState>,
    /// The reader waits here, under the seat's lock.
    pub(super) cv: Condvar,
}

pub(super) struct SeatState {
    pub(super) stream: StreamState,
    /// The mux whose link carries it now; `None` while the link is down.
    link: Option<Weak<Shared>>,
    waker: Option<Waker>,
    /// The [`ResumableStream`] is gone: what arrives is credited back.
    pub(super) dropped: bool,
    /// This side asked the peer to stop sending: the `Cancel` goes again
    /// on each link until the peer's `End` comes, in case a cut lost it.
    cancel_sent: bool,
    /// The `recv_next` this side last acknowledged.
    pub(super) acked: u64,
    /// The peer's `End` has arrived, on some link. Unlike `closed_in`, a
    /// resume doesn't clear it, so a hang-up signal keeps it.
    pub(super) peer_ended: bool,
}

impl Seat {
    fn new(chan: u16, stream: StreamState) -> Seat {
        Seat {
            chan,
            state: Mutex::new(SeatState {
                stream,
                link: None,
                waker: None,
                dropped: false,
                cancel_sent: false,
                acked: 0,
                peer_ended: false,
            }),
            cv: Condvar::new(),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, SeatState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The mux it's on, if the link is up.
    fn link(&self) -> Option<Arc<Shared>> {
        self.lock().link()
    }

    /// Runs `here` under the lock of the mux the stream is on and the
    /// seat's, or `away` under the seat's alone while the link is down.
    fn locked<R>(
        &self,
        mut here: impl FnMut(&Shared, &mut State, MutexGuard<'_, SeatState>) -> R,
        mut away: impl FnMut(&mut SeatState) -> R,
    ) -> R {
        loop {
            let Some(shared) = self.link() else {
                let mut s = self.lock();
                if s.link().is_some() {
                    continue;
                }
                return away(&mut s);
            };
            let mut guard = shared.lock();
            let s = self.lock();
            if s.on(&shared) {
                return here(&shared, &mut guard, s);
            }
        }
    }
}

impl SeatState {
    /// Whether `shared`'s link carries it now.
    pub(super) fn on(&self, shared: &Shared) -> bool {
        self.link
            .as_ref()
            .is_some_and(|w| std::ptr::eq(w.as_ptr(), shared))
    }

    fn link(&self) -> Option<Arc<Shared>> {
        self.link.as_ref()?.upgrade()
    }

    /// Its link is lost: it waits for the next.
    pub(super) fn detach(&mut self) {
        self.link = None;
        self.stream.sending.detach();
    }

    pub(super) fn wake(&mut self, cv: &Condvar, wakes: &mut Vec<Waker>) {
        cv.notify_all();
        wakes.extend(self.waker.take());
    }

    /// Why this side may not send on it, if so.
    fn sendable(&self) -> Result<(), MuxError> {
        if let Some(why) = &self.stream.failed {
            return Err(MuxError::LinkLost(Lost::Protocol(why.clone())));
        }
        if self.stream.stopped {
            return Err(MuxError::Cancelled);
        }
        if self.stream.sending.ended.is_some() {
            return Err(MuxError::Ended);
        }
        Ok(())
    }

    /// Keeps `bytes` to send once a link is back.
    fn keep(&mut self, chan: u16, bytes: Vec<u8>) -> Result<(), MuxError> {
        if self.stream.sending.send_detached(bytes) {
            Ok(())
        } else {
            Err(MuxError::Overflow {
                chan,
                cap: self.stream.sending.cap(),
            })
        }
    }
}

/// Puts `seat` on `shared`'s link: it sends there what it has ready, and
/// takes up what the peer sent on its channel before it was claimed.
pub(super) fn attach(
    shared: &Arc<Shared>,
    st: &mut State,
    seat: &Arc<Seat>,
    mut s: MutexGuard<'_, SeatState>,
) -> Result<(), MuxError> {
    let chan = seat.chan;
    s.link = Some(Arc::downgrade(shared));
    s.stream.epoch += 1;
    st.spent.insert(chan);
    st.resumable.insert(chan, seat.clone());
    shared.pump(st, chan, &mut s);
    if s.cancel_sent && !s.stream.closed_in {
        shared.urgent_empty(st, Kind::Cancel, chan, 0);
    }
    drop(s);
    let Some(r) = st.routes.remove(&(chan, 0)) else {
        return Ok(());
    };
    debug_assert_eq!(r.holder, Holder::Unclaimed);
    st.unclaimed -= 1;
    st.unclaimed_bytes -= r.inbox.iter().map(held).sum::<usize>();
    let mut replay: Vec<(Kind, Vec<u8>)> = r
        .inbox
        .into_iter()
        .map(|ev| match ev {
            Event::Data(body) => (Kind::Data, body),
            Event::End(status) => (
                Kind::End,
                postcard::to_allocvec(&status).expect("a status encodes"),
            ),
        })
        .collect();
    if r.stopped {
        replay.push((Kind::Cancel, Vec::new()));
    }
    for (kind, body) in replay {
        let h = Header {
            kind,
            chan,
            id: 0,
            body_len: body.len(),
        };
        if let Err(lost) = shared.on_resumable(st, seat, &h, &body, false) {
            shared.lose(st, lost.clone());
            return Err(MuxError::LinkLost(lost));
        }
    }
    Ok(())
}

/// Makes a resumable stream on `shared`'s link.
pub(super) fn resumable(
    shared: &Arc<Shared>,
    st: &mut State,
    chan: u16,
    cap: u64,
    overflow: Overflow,
) -> Result<ResumableStream, MuxError> {
    let seat = Arc::new(Seat::new(chan, StreamState::new(cap, overflow)));
    attach(shared, st, &seat, seat.lock())?;
    Ok(ResumableStream { seat })
}

/// Takes `handle`'s stream up on `shared`'s link, the peer's side of it
/// being `peer`. Returns the link it was on before, if that one hasn't
/// seen it's lost yet.
pub(super) fn resume(
    shared: &Arc<Shared>,
    st: &mut State,
    handle: &ResumeHandle,
    peer: StreamResume,
) -> Result<Option<Arc<Shared>>, MuxError> {
    let seat = &handle.seat;
    let chan = seat.chan;
    let refuse = |why: String| MuxError::Resume { chan, why };
    if peer.chan() != chan {
        return Err(refuse(format!(
            "the peer's answer is for channel {}",
            peer.chan()
        )));
    }
    let mut s = seat.lock();
    if let Some(why) = &s.stream.failed {
        return Err(refuse(why.clone()));
    }
    s.stream
        .sending
        .resume_at(peer.recv_next())
        .map_err(refuse)?;
    let lost = match peer {
        StreamResume::Gap { lost, .. } => lost,
        StreamResume::From(_) => 0,
    };
    if s.stream.restart_receiving(lost).is_none() {
        return Err(refuse(format!(
            "a gap of {lost} bytes overflows the offset"
        )));
    }
    if s.dropped {
        // Nobody reads it: a gap or what comes again is read already.
        s.stream.unread_dropped();
    }
    s.wake(&seat.cv, &mut st.wakes);
    let before = s.link().filter(|old| !Arc::ptr_eq(old, shared));
    attach(shared, st, seat, s)?;
    Ok(before)
}

/// A resumable stream (D § 7, "Resumable streams"), made by
/// [`crate::Mux::resumable`]: a dynamic channel's bytes, both ways, that
/// outlive the link. Its `Data` bodies are [`crate::Chunk`]s numbered by
/// offset, and its `Credit`s acknowledge what the reader has taken.
///
/// It sends and receives like a [`Stream`], waiting for credit while the
/// link is up. When the link is lost it doesn't end: what it sends is kept,
/// up to the cap it was made with, and what the reader hasn't taken is
/// asked for again on the next link. That link's mux takes it up with
/// [`crate::Mux::resume`], and each side resends from the other's
/// `recv_next`, so every byte arrives once, in order. On the server, past
/// the cap the oldest bytes go, and the resume answers with a gap
/// ([`StreamEvent::Gap`] at the client); on the client a send past it fails
/// with [`MuxError::Overflow`] instead.
///
/// Dropped, it ends its direction and cancels the other's, on this link
/// or, while it's down, once a resume takes its [`ResumeHandle`] up.
pub struct ResumableStream {
    seat: Arc<Seat>,
}

/// What the code that reconnects holds of a [`ResumableStream`]: where it
/// has got to, for `Hello.resume` and `Welcome.streams`, and the handle
/// [`crate::Mux::resume`] takes up.
#[derive(Clone)]
pub struct ResumeHandle {
    seat: Arc<Seat>,
}

enum Attempt {
    Done,
    /// No credit yet, or the resend comes first.
    Wait,
    /// It moved to another link meanwhile: look again.
    Moved,
}

impl ResumableStream {
    pub fn chan(&self) -> u16 {
        self.seat.chan
    }

    pub fn handle(&self) -> ResumeHandle {
        ResumeHandle {
            seat: self.seat.clone(),
        }
    }

    /// Decodes a typed body from a [`StreamEvent::Data`].
    pub fn decode<'a, T: Deserialize<'a>>(&self, bytes: &'a [u8]) -> Result<T, FrameError> {
        let header = Header {
            kind: Kind::Data,
            chan: self.seat.chan,
            id: 0,
            body_len: bytes.len(),
        };
        frame::body(&header, bytes)
    }

    /// Refuses `bytes` no chunk could carry.
    fn check_len(bytes: &[u8]) -> Result<(), MuxError> {
        let n = frame::encoded_len(&ChunkRef {
            offset: u64::MAX,
            bytes,
        })?;
        if n > MAX_DATA {
            return Err(MuxError::TooLong(n));
        }
        Ok(())
    }

    /// Queues `bytes` on `shared`'s link if the stream is on it, has
    /// caught up with its resend and has the credit.
    fn attempt(
        &self,
        shared: &Shared,
        st: &mut State,
        bytes: &mut Option<Vec<u8>>,
    ) -> Result<Attempt, MuxError> {
        let chan = self.seat.chan;
        let mut s = self.seat.lock();
        if !s.on(shared) {
            return Ok(Attempt::Moved);
        }
        s.sendable()?;
        let Some(b) = bytes.take() else {
            return Ok(Attempt::Done);
        };
        if st.closing {
            // This link is ending: the next carries it.
            s.keep(chan, b)?;
            return Ok(Attempt::Done);
        }
        if !s.stream.sending.caught_up() {
            *bytes = Some(b);
            return Ok(Attempt::Wait);
        }
        let n = b.len() as u64;
        if !s.stream.sending.fits(n) {
            // A buffer that can't drop its oldest waits for acknowledgements
            // to bring it under the cap, so a cut finds it there.
            if n > s.stream.sending.cap() {
                return Err(MuxError::Overflow {
                    chan,
                    cap: s.stream.sending.cap(),
                });
            }
            *bytes = Some(b);
            return Ok(Attempt::Wait);
        }
        let offset = s.stream.sending.next();
        let frame = frame::encode(Kind::Data, chan, 0, &ChunkRef { offset, bytes: &b })?;
        let n = (frame.len() - HEADER) as u64;
        let sc = shared.send_chan(st, chan);
        if sc.credit < n {
            *bytes = Some(b);
            return Ok(Attempt::Wait);
        }
        sc.credit -= n;
        s.stream.sending.send(b);
        let out = Out {
            kind: Kind::Data,
            id: 0,
            credit: n,
            bytes: frame,
        };
        shared.push(st, chan, out);
        Ok(Attempt::Done)
    }

    /// Keeps `bytes` while the link is down. `None` if it's up after all.
    fn keep_away(&self, bytes: &mut Option<Vec<u8>>) -> Option<Result<(), MuxError>> {
        let mut s = self.seat.lock();
        if s.link().is_some() {
            return None;
        }
        let kept = s.sendable().and_then(|()| match bytes.take() {
            Some(b) => s.keep(self.seat.chan, b),
            None => Ok(()),
        });
        Some(kept)
    }

    fn send_kept(&self, bytes: Vec<u8>, wait: bool) -> Result<(), MuxError> {
        Self::check_len(&bytes)?;
        if bytes.is_empty() {
            // An empty write is done: no chunk carries nothing.
            return self.seat.lock().sendable();
        }
        let mut bytes = Some(bytes);
        loop {
            let Some(shared) = self.seat.link() else {
                match self.keep_away(&mut bytes) {
                    Some(kept) => return kept,
                    None => continue,
                }
            };
            let mut st = shared.lock();
            match self.attempt(&shared, &mut st, &mut bytes)? {
                Attempt::Done => return Ok(()),
                Attempt::Moved => {}
                Attempt::Wait if !wait => return Err(MuxError::Full(self.seat.chan)),
                Attempt::Wait => {
                    let cv = shared.send_chan(&mut st, self.seat.chan).cv.clone();
                    st.wait(&cv);
                }
            }
        }
    }

    async fn send_kept_async(&self, bytes: Vec<u8>) -> Result<(), MuxError> {
        Self::check_len(&bytes)?;
        if bytes.is_empty() {
            return self.seat.lock().sendable();
        }
        let mut bytes = Some(bytes);
        poll_fn(|cx| {
            loop {
                let Some(shared) = self.seat.link() else {
                    match self.keep_away(&mut bytes) {
                        Some(kept) => return Poll::Ready(kept),
                        None => continue,
                    }
                };
                let mut st = shared.lock();
                match self.attempt(&shared, &mut st, &mut bytes) {
                    Ok(Attempt::Done) => return Poll::Ready(Ok(())),
                    Ok(Attempt::Moved) => {}
                    Ok(Attempt::Wait) => {
                        let sc = shared.send_chan(&mut st, self.seat.chan);
                        super::state::register(&mut sc.wakers, cx);
                        return Poll::Pending;
                    }
                    Err(e) => return Poll::Ready(Err(e)),
                }
            }
        })
        .await
    }

    /// Sends `bytes` as the stream's next chunk, waiting for credit while
    /// the link is up; while it's down, keeps them for the next.
    pub fn send_bytes(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.send_kept(bytes.to_vec(), true)
    }

    /// Sends `body`, in postcard, as one chunk.
    pub fn send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.send_kept(encode_body(body)?, true)
    }

    /// [`ResumableStream::send_bytes`], or [`MuxError::Full`] if it would
    /// wait.
    pub fn try_send_bytes(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.send_kept(bytes.to_vec(), false)
    }

    pub fn try_send<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.send_kept(encode_body(body)?, false)
    }

    pub async fn send_bytes_async(&self, bytes: &[u8]) -> Result<(), MuxError> {
        self.send_kept_async(bytes.to_vec()).await
    }

    pub async fn send_async<T: Serialize + ?Sized>(&self, body: &T) -> Result<(), MuxError> {
        self.send_kept_async(encode_body(body)?).await
    }

    fn locked<R>(
        &self,
        here: impl FnMut(&Shared, &mut State, MutexGuard<'_, SeatState>) -> R,
        away: impl FnMut(&mut SeatState) -> R,
    ) -> R {
        self.seat.locked(here, away)
    }

    /// Asks the peer to stop sending, on this link or, while it's down, the
    /// next. This side's direction goes on. What was on its way still
    /// arrives, at most the channel's window of it.
    pub fn cancel(&self) {
        let chan = self.seat.chan;
        self.locked(
            |shared, st, mut s| {
                let cancel = !s.stream.closed_in && !s.cancel_sent;
                s.cancel_sent |= cancel;
                drop(s);
                if cancel {
                    shared.urgent_empty(st, Kind::Cancel, chan, 0);
                }
            },
            // Sent once a resume takes it up.
            |s| s.cancel_sent |= !s.stream.closed_in,
        );
    }

    /// Ends this side's direction, after what it has sent, on this link
    /// or, while it's down, the next.
    pub fn end(&self, status: Status) -> Result<(), MuxError> {
        let chan = self.seat.chan;
        let mark = |s: &mut SeatState| -> Result<(), MuxError> {
            s.sendable().or_else(|e| match e {
                // The peer cancelled: an End still goes.
                MuxError::Cancelled if s.stream.sending.ended.is_none() => Ok(()),
                e => Err(e),
            })?;
            s.stream.sending.ended = Some(status.clone());
            Ok(())
        };
        self.locked(
            |shared, st, mut s| {
                mark(&mut s)?;
                shared.pump(st, chan, &mut s);
                Ok(())
            },
            |s| mark(s),
        )
    }

    /// Takes the next event, with what's needed to return its credit to
    /// the link it came on ([`ResumableStream::give_back`]).
    fn take(s: &mut SeatState) -> Poll<Option<(Waiting, Option<Arc<Shared>>)>> {
        let Some(w) = s.stream.inbox.pop_front() else {
            return if s.stream.finished {
                Poll::Ready(None)
            } else {
                Poll::Pending
            };
        };
        s.stream.taken(&w.event);
        let link = (w.epoch == s.stream.epoch).then(|| s.link()).flatten();
        Poll::Ready(Some((w, link)))
    }

    /// Returns what `w` took to `link`'s peer, if the stream is still on
    /// that link: an `End` returns everything owed. What it took is
    /// acknowledged at once even with no grant due and more still unread:
    /// the peer may be waiting at a cap smaller than a quarter window, and
    /// this side can't tell, so every read that moves `recv_next` says so.
    /// Called with no lock held.
    fn give_back(&self, w: &Waiting, link: Option<Arc<Shared>>) -> Option<()> {
        let shared = link?;
        let end = matches!(w.event, StreamEvent::End(_));
        let chan = self.seat.chan;
        let mut guard = shared.lock();
        let s = self.seat.lock();
        if !s.on(&shared) || s.stream.epoch != w.epoch {
            return None;
        }
        let unacked = s.acked < s.stream.recv_next;
        drop(s);
        let granted = (w.credit > 0 || end) && shared.consumed(&mut guard, chan, w.credit, end);
        if unacked && !granted {
            shared.credit_frame(&mut guard, chan, 0);
        }
        Some(())
    }

    /// The next event, waiting for one; `None` once the `End` has been
    /// taken. A lost link doesn't end it: it waits for the next.
    pub fn recv(&mut self) -> Option<StreamEvent> {
        let mut s = self.seat.lock();
        let (w, link) = loop {
            match Self::take(&mut s) {
                Poll::Ready(Some(taken)) => break taken,
                Poll::Ready(None) => return None,
                Poll::Pending => s = self.seat.cv.wait(s).unwrap_or_else(PoisonError::into_inner),
            }
        };
        drop(s);
        self.give_back(&w, link);
        Some(w.event)
    }

    pub fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<StreamEvent>> {
        let mut s = self.seat.lock();
        match Self::take(&mut s) {
            Poll::Ready(Some((w, link))) => {
                drop(s);
                self.give_back(&w, link);
                Poll::Ready(Some(w.event))
            }
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => {
                s.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    pub async fn recv_async(&mut self) -> Option<StreamEvent> {
        poll_fn(|cx| self.poll_recv(cx)).await
    }
}

fn encode_body<T: Serialize + ?Sized>(body: &T) -> Result<Vec<u8>, MuxError> {
    postcard::to_allocvec(body).map_err(|e| MuxError::Frame(FrameError::Encode(e.to_string())))
}

impl Drop for ResumableStream {
    fn drop(&mut self) {
        let chan = self.seat.chan;
        self.locked(
            |shared, st, mut s| {
                s.dropped = true;
                let epoch = s.stream.epoch;
                let leftover: usize = (s.stream.inbox.iter())
                    .filter(|w| w.epoch == epoch)
                    .map(|w| w.credit)
                    .sum();
                s.stream.unread_dropped();
                if s.stream.sending.ended.is_none() && s.stream.failed.is_none() {
                    s.stream.sending.ended = Some(Status::Ok);
                }
                let cancel = !s.stream.closed_in && !s.cancel_sent;
                s.cancel_sent |= cancel;
                shared.pump(st, chan, &mut s);
                drop(s);
                if cancel {
                    shared.urgent_empty(st, Kind::Cancel, chan, 0);
                }
                shared.consumed(st, chan, leftover, true);
            },
            |s| {
                // The End and the Cancel go once a resume takes it up.
                s.dropped = true;
                s.stream.unread_dropped();
                if s.stream.sending.ended.is_none() && s.stream.failed.is_none() {
                    s.stream.sending.ended = Some(Status::Ok);
                }
                s.cancel_sent |= !s.stream.closed_in;
            },
        );
        self.seat.cv.notify_all();
    }
}

impl ResumableStream {
    /// A handle another thread can wait on until the peer hangs up
    /// ([`StopSignal::wait`]), without holding or reading the stream: the
    /// peer ended its direction or cancelled, which a stream nobody reads
    /// would otherwise miss, or this stream was dropped. A lost link isn't
    /// a hang-up: it follows the stream across links, so an `End` or
    /// `Cancel` that arrives on the one a resume took up stops it.
    pub fn hang_up_signal(&self) -> StopSignal {
        StopSignal {
            on: Watched::Seat(self.seat.clone()),
            released: Arc::new(AtomicBool::new(false)),
            at_end: true,
        }
    }
}

impl ResumeHandle {
    pub fn chan(&self) -> u16 {
        self.seat.chan
    }

    /// The next byte of the peer's this side's reader hasn't taken: what
    /// it acknowledges, and resumes from.
    pub fn recv_next(&self) -> u64 {
        self.seat.lock().stream.recv_next
    }

    /// The bytes that arrived and wait to be read.
    pub fn unread(&self) -> u64 {
        self.seat.lock().stream.unread()
    }

    /// This side's entry in `Hello.resume`. The resume that follows takes
    /// the peer's resend as starting here, though more may be read first.
    pub fn offset(&self) -> StreamOffset {
        StreamOffset {
            chan: self.seat.chan,
            recv_next: self.seat.lock().stream.advertise(),
        }
    }

    /// Gives up the answer [`ResumeHandle::answer`] gave, for a handshake
    /// that failed: while the link is down, the cap's policy applies again.
    pub fn withdraw_answer(&self) {
        let chan = self.seat.chan;
        self.seat.locked(
            |shared, st, mut s| {
                s.stream.sending.withdraw_answer(false);
                drop(s);
                // A send held to the cap may go now.
                shared.wake_senders(st, chan);
            },
            |s| s.stream.sending.withdraw_answer(true),
        );
    }

    /// The bytes this side keeps to resend: sent and not acknowledged yet,
    /// or kept while the link was down.
    pub fn buffered(&self) -> u64 {
        self.seat.lock().stream.sending.held()
    }

    /// Whether a link carries it now.
    pub fn is_attached(&self) -> bool {
        self.seat.link().is_some()
    }

    /// The server's entry in `Welcome.streams` for a client that expects
    /// `peer_recv_next`: `From` with this side's `recv_next`, or `Gap` with
    /// the exact count lost if the bytes from there are gone. Nothing more
    /// is dropped until [`crate::Mux::resume`] takes it up: past the cap,
    /// sends fail with [`MuxError::Overflow`] meanwhile. If the handshake
    /// fails, [`ResumeHandle::withdraw_answer`].
    pub fn answer(&self, peer_recv_next: u64) -> Result<StreamResume, MuxError> {
        let chan = self.seat.chan;
        let mut s = self.seat.lock();
        if let Some(why) = &s.stream.failed {
            return Err(MuxError::Resume {
                chan,
                why: why.clone(),
            });
        }
        let lost = (s.stream.sending.answer(peer_recv_next))
            .map_err(|why| MuxError::Resume { chan, why })?;
        let recv_next = s.stream.advertise();
        Ok(if lost == 0 {
            StreamResume::From(StreamOffset { chan, recv_next })
        } else {
            StreamResume::Gap {
                chan,
                recv_next,
                lost,
            }
        })
    }
}
