//! A request that stays open, followed across links: a watch on channel 2,
//! the session's listening ports on channel 7 (D § 2.2's subscriptions).
//!
//! [`follow`] sends the request and returns once the server's first `Data`
//! has come, which says the subscription is in place. A thread then feeds
//! each `Data`, decoded, to the [`Subscription`] until it is dropped, which
//! cancels the request. When the link drops, the thread sends the request
//! again on the next connection, as the caller has changed it for that: a
//! watch says how much it got, so the server can go on from there.

use super::conn::{Attempt, Conn, Failed, Retry};
use super::fs::{ended, request};
use super::{Wakeup, wire};
use fe_host::Subscription;
use fe_remote_proto::{Event, Status, Stream};
use serde::Serialize;
use std::io;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::task::{Context, Poll, Waker};

/// How a subscription reads its server's bodies.
pub(super) struct Follow<Op, T> {
    pub(super) chan: u16,
    pub(super) op: Op,
    /// Names the forwarding thread.
    pub(super) name: &'static str,
    /// A `Data` body as what the subscription delivers, `None` for one
    /// that delivers nothing; an error ends the subscription.
    pub(super) decode: fn(&Stream, &[u8]) -> io::Result<Option<T>>,
    /// Told of each item delivered, to keep count in `op`.
    pub(super) delivered: fn(&mut Op, &T),
    /// Makes `op` the one that runs again on a next connection.
    pub(super) again: fn(&mut Op),
}

/// Sends `follow.op` on `conn` and follows it: see the module's docs.
pub(super) fn follow<Op, T>(conn: &Conn, follow: Follow<Op, T>) -> io::Result<Subscription<T>>
where
    Op: Serialize + Send + 'static,
    T: Send + 'static,
{
    let wake = Arc::new(Wakeup::default());
    let ((stream, first), attempt) = conn.run_on(Retry::Once, |attempt| {
        start(attempt, follow.chan, &follow.op, &wake)
    })?;
    let (tx, rx) = mpsc::channel();
    let name = follow.name;
    let following = Following {
        conn: conn.clone(),
        follow,
        attempt,
        stream,
        tx,
        wake: wake.clone(),
    };
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || following.forward(first))?;
    Ok(Subscription::new(rx, Unfollow(wake)))
}

/// Sends the request and waits for the server's first body, unless `wake`
/// is stopped first, which cancels the request.
fn start<Op: Serialize>(
    attempt: &Attempt,
    chan: u16,
    op: &Op,
    wake: &Arc<Wakeup>,
) -> Result<(Stream, Vec<u8>), Failed> {
    let waker = Waker::from(wake.clone());
    let mut cx = Context::from_waker(&waker);
    let mut stream = request(attempt.mux(), chan, op)?;
    loop {
        if wake.stopped() {
            return Err(Failed::Io(io::ErrorKind::Interrupted.into()));
        }
        match stream.poll_recv(&mut cx) {
            Poll::Pending => wake.wait(None),
            Poll::Ready(Some(Event::Data(first))) => return Ok((stream, first)),
            Poll::Ready(Some(Event::End(status))) => {
                ended(status)?;
                return Err(Failed::Io(wire::invalid(
                    "a subscription ended as it started",
                )));
            }
            Poll::Ready(None) => return Err(Failed::Lost),
        }
    }
}

/// A subscription's source: dropping it stops the forwarding thread,
/// which drops the request, cancelling it.
struct Unfollow(Arc<Wakeup>);

impl Drop for Unfollow {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// One subscription's forwarding thread.
struct Following<Op, T> {
    conn: Conn,
    follow: Follow<Op, T>,
    attempt: Attempt,
    stream: Stream,
    tx: Sender<T>,
    wake: Arc<Wakeup>,
}

impl<Op: Serialize, T> Following<Op, T> {
    fn forward(mut self, first: Vec<u8>) {
        if !self.deliver(&first) {
            return;
        }
        let waker = Waker::from(self.wake.clone());
        let mut cx = Context::from_waker(&waker);
        while !self.wake.stopped() {
            match self.stream.poll_recv(&mut cx) {
                Poll::Pending => self.wake.wait(None),
                Poll::Ready(Some(Event::Data(bytes))) => {
                    if !self.deliver(&bytes) {
                        return;
                    }
                }
                Poll::Ready(Some(Event::End(Status::LinkLost)) | None) => {
                    if !self.again() {
                        return;
                    }
                }
                // The host stopped, or failed to: nothing more comes.
                Poll::Ready(Some(Event::End(_))) => return,
            }
        }
    }

    /// Decodes `bytes` and sends what they say: false once nothing more
    /// should be.
    fn deliver(&mut self, bytes: &[u8]) -> bool {
        match (self.follow.decode)(&self.stream, bytes) {
            Ok(Some(item)) => {
                (self.follow.delivered)(&mut self.follow.op, &item);
                self.tx.send(item).is_ok()
            }
            Ok(None) => true,
            Err(_) => false,
        }
    }

    /// Sends the request again on the next connection: false if there's
    /// none, or the host refuses.
    fn again(&mut self) -> bool {
        (self.follow.again)(&mut self.follow.op);
        loop {
            let wake = self.wake.clone();
            let next = self.conn.next_unless(&self.attempt, || wake.stopped());
            let Ok(Some(next)) = next else {
                return false;
            };
            self.attempt = next;
            match start(&self.attempt, self.follow.chan, &self.follow.op, &self.wake) {
                Ok((stream, first)) => {
                    self.stream = stream;
                    return self.deliver(&first);
                }
                Err(Failed::Lost) => {}
                Err(Failed::Io(_)) => return false,
            }
        }
    }
}
