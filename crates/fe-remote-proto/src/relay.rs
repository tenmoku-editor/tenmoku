//! [`Relay`]: a dynamic channel's [`Stream`] spliced to a TCP connection,
//! both ways (D § 8: each forwarded connection "relays bytes both ways";
//! § 5: a debug adapter's TCP port goes the same way). Both ends of a
//! forward run one: the client with the connection its listener accepted,
//! the host with the one `Open{Tcp}` made.
//!
//! Each direction is a thread. One reads the socket and sends each read as
//! an opaque `Data` body, held to the channel's credit, so a peer that
//! stops reading stops this socket's reads in turn. The other writes what
//! arrives. A socket's EOF is the channel's `End(Ok)`, and the peer's
//! `End(Ok)` half-closes the socket, so a half-close crosses intact.
//! Anything else (a failed read or write, a cancel, a lost link, or
//! [`Relay::close`]) drops the connection both ways, at both ends: this
//! side cancels the channel and ends its own direction `Cancelled`, which
//! the peer still hears after it has ended its own (a cancel then says
//! nothing), and a direction waiting for credit gives up. A third thread
//! waits on the stream's [`StopSignal`] and shuts the socket the moment the
//! peer cancels or the link goes, whatever the other two are blocked on: a
//! read of an idle socket, a write to a program that stopped reading, or
//! nothing at all after a half-close.
//!
//! Once both directions have ended, the socket and the stream are let go,
//! whoever still holds the [`Relay`].

use crate::mux::{Event, MuxError, StopSignal, Stream};
use crate::{CHUNK, IoError, Status};
use std::future::Future as _;
use std::io::{self, Read as _, Write as _};
use std::net::{Shutdown, TcpStream};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

/// One TCP connection relayed over one channel. Dropping the handle leaves
/// the relay running: it ends when the connection or the link does, or at
/// [`Relay::close`].
pub struct Relay {
    shared: Arc<Shared>,
}

struct Shared {
    chan: u16,
    /// Sends and receives take turns under this lock, and never wait while
    /// holding it, so neither direction holds the other up. `None` once
    /// both have ended.
    stream: Mutex<Option<Stream>>,
    /// For shutting the socket from any thread. `None` once both
    /// directions have ended.
    tcp: Mutex<Option<TcpStream>>,
    /// Shut both ways already, so it's done once. Set, the connection is
    /// dropped: neither direction waits any more, and this side's ends
    /// `Cancelled`.
    shut: AtomicBool,
    /// Says when the peer cancels or the link is lost.
    stop: StopSignal,
    /// Wakes the thread that sends, when credit comes or sending stops.
    sending: Arc<Wakeup>,
    /// Wakes the thread that receives.
    receiving: Arc<Wakeup>,
    /// The directions still running.
    running: AtomicUsize,
    finished: Mutex<bool>,
    finished_cv: Condvar,
}

/// Relays `tcp` over `stream`, a dynamic channel's, until both directions
/// have ended. Fails only if the socket can't be cloned or a thread can't
/// start, and then the connection is dropped.
pub fn relay(stream: Stream, tcp: TcpStream) -> io::Result<Relay> {
    let reader = tcp.try_clone()?;
    let writer = tcp.try_clone()?;
    let shared = Arc::new(Shared {
        chan: stream.chan(),
        stop: stream.stop_signal(),
        stream: Mutex::new(Some(stream)),
        tcp: Mutex::new(Some(tcp)),
        shut: AtomicBool::new(false),
        sending: Arc::default(),
        receiving: Arc::default(),
        running: AtomicUsize::new(2),
        finished: Mutex::new(false),
        finished_cv: Condvar::new(),
    });
    let watch = shared.clone();
    let spawned = thread::Builder::new()
        .name(format!("remote-tcp-stop-{}", shared.chan))
        .stack_size(WATCH_STACK)
        .spawn(move || {
            if watch.stop.wait() {
                watch.shut_socket();
            }
        });
    if let Err(e) = spawned {
        shared.drop_connection();
        shared.finish();
        shared.finish();
        return Err(e);
    }
    let up = shared.clone();
    let spawned = thread::Builder::new()
        .name(format!("remote-tcp-out-{}", shared.chan))
        .spawn(move || {
            up.socket_to_channel(reader);
            up.finish();
        });
    if let Err(e) = spawned {
        shared.drop_connection();
        shared.finish();
        shared.finish();
        return Err(e);
    }
    let down = shared.clone();
    let spawned = thread::Builder::new()
        .name(format!("remote-tcp-in-{}", shared.chan))
        .spawn(move || {
            down.channel_to_socket(writer);
            down.finish();
        });
    if let Err(e) = spawned {
        // The direction that did start ends on the dropped connection.
        shared.drop_connection();
        shared.finish();
        return Err(e);
    }
    Ok(Relay { shared })
}

/// The stop watcher's stack: it only waits.
const WATCH_STACK: usize = 64 * 1024;

impl Relay {
    /// The channel it relays over.
    pub fn chan(&self) -> u16 {
        self.shared.chan
    }

    /// Drops the connection both ways, at both ends.
    pub fn close(&self) {
        self.shared.drop_connection();
    }

    /// Both directions have ended.
    pub fn finished(&self) -> bool {
        *self.shared.lock_finished()
    }

    /// Waits for both directions to end.
    pub fn wait(&self) {
        let mut finished = self.shared.lock_finished();
        while !*finished {
            finished = (self.shared.finished_cv.wait(finished)).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relay")
            .field("chan", &self.shared.chan)
            .finish_non_exhaustive()
    }
}

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Option<Stream>> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_finished(&self) -> MutexGuard<'_, bool> {
        self.finished.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One direction has ended. After the second, the stream and the
    /// socket go, and so does the stop watcher.
    fn finish(&self) {
        if self.running.fetch_sub(1, Ordering::SeqCst) != 1 {
            return;
        }
        self.stop.release();
        drop(self.stream().take());
        drop(self.tcp.lock().unwrap_or_else(|e| e.into_inner()).take());
        *self.lock_finished() = true;
        self.finished_cv.notify_all();
    }

    /// Cancels the channel and shuts the socket both ways: the thread that
    /// reads it sees EOF and ends this side's direction.
    fn drop_connection(&self) {
        if let Some(stream) = self.stream().as_ref() {
            stream.cancel();
        }
        self.shut_socket();
    }

    /// Shuts the socket both ways, which ends a blocked read or write on
    /// it, and wakes a direction waiting on the channel: a send short of
    /// credit gives up.
    fn shut_socket(&self) {
        if self.shut.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(tcp) = self.tcp.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tcp.shutdown(Shutdown::Both);
        }
        self.sending.wake_up();
        self.receiving.wake_up();
    }

    /// The connection has been dropped.
    fn aborted(&self) -> bool {
        self.shut.load(Ordering::SeqCst)
    }

    /// Ends this side's direction, unless it has ended or the link is gone.
    fn end(&self, status: Status) {
        if let Some(stream) = self.stream().as_ref() {
            let _ = stream.end(status);
        }
    }

    fn socket_to_channel(&self, mut tcp: TcpStream) {
        let mut buf = vec![0; CHUNK];
        loop {
            let n = match tcp.read(&mut buf) {
                // The EOF of a socket shut here isn't the program's.
                Ok(0) if self.aborted() => return self.end(Status::Cancelled),
                Ok(0) => return self.end(Status::Ok),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // Nor is its error: data reaching a socket shut both ways
                // is answered with a reset, which the read may see first.
                Err(_) if self.aborted() => return self.end(Status::Cancelled),
                Err(e) => {
                    self.drop_connection();
                    return self.end(Status::Error(IoError::from(&e)));
                }
            };
            match self.send(&buf[..n]) {
                Ok(()) => {}
                Err(MuxError::Cancelled) => {
                    // The peer's socket is gone, or this one is.
                    self.shut_socket();
                    return self.end(Status::Cancelled);
                }
                Err(_) => {
                    // The link is lost, or the stream has ended.
                    return self.shut_socket();
                }
            }
        }
    }

    /// Sends `bytes`, waiting for credit with the stream's lock let go.
    /// [`MuxError::Cancelled`] once the connection is dropped.
    fn send(&self, bytes: &[u8]) -> Result<(), MuxError> {
        let waker = Waker::from(self.sending.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            if self.aborted() {
                return Err(MuxError::Cancelled);
            }
            {
                let guard = self.stream();
                let stream = guard.as_ref().ok_or(MuxError::Ended)?;
                let sent = pin!(stream.send_bytes_async(bytes));
                if let Poll::Ready(r) = sent.poll(&mut cx) {
                    return r;
                }
            }
            self.sending.wait();
        }
    }

    fn channel_to_socket(&self, mut tcp: TcpStream) {
        let waker = Waker::from(self.receiving.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            if self.aborted() {
                return;
            }
            let event = match self.stream().as_mut() {
                Some(stream) => stream.poll_recv(&mut cx),
                None => Poll::Ready(None),
            };
            match event {
                Poll::Ready(Some(Event::Data(bytes))) => {
                    if tcp.write_all(&bytes).is_err() {
                        return self.drop_connection();
                    }
                }
                Poll::Ready(Some(Event::End(Status::Ok))) => {
                    // A cancel or a lost link after this still shuts the
                    // socket: the stop watcher waits on.
                    let _ = tcp.shutdown(Shutdown::Write);
                    return;
                }
                Poll::Ready(Some(Event::End(_)) | None) => return self.shut_socket(),
                Poll::Pending => self.receiving.wait(),
            }
        }
    }
}

/// A flag and a condvar, as a waker: a wake before the wait isn't lost.
/// For a thread that polls a [`Stream`] and blocks between polls, as each
/// direction of a relay does.
#[derive(Default)]
pub struct Wakeup {
    woken: Mutex<bool>,
    changed: Condvar,
}

impl Wakeup {
    /// Waits for a wake since the last wait.
    pub fn wait(&self) {
        let mut woken = self.woken.lock().unwrap_or_else(|e| e.into_inner());
        while !*woken {
            woken = (self.changed.wait(woken)).unwrap_or_else(|e| e.into_inner());
        }
        *woken = false;
    }

    pub fn wake_up(&self) {
        *self.woken.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_all();
    }
}

impl Wake for Wakeup {
    fn wake(self: Arc<Self>) {
        self.wake_up();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.wake_up();
    }
}
