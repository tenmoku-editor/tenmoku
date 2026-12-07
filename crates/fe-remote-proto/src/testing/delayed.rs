//! `Delayed` (D § 12): a link with injected one-way latency each way and,
//! optionally, a bandwidth cap, so the protocol can be measured as if over
//! a network; and the same link cut after a chosen byte, as a dropped
//! connection (D § 7). Ported from `tools/remote-spike/src/transport.rs`.

use crate::Link;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// The network a [`delayed`] link pretends to be.
#[derive(Clone, Copy, Debug)]
pub struct Latency {
    /// Added to each direction.
    pub one_way: Duration,
    /// Each direction's bandwidth; `None` for no cap.
    pub bytes_per_sec: Option<f64>,
}

impl Latency {
    pub fn one_way(one_way: Duration) -> Latency {
        Latency {
            one_way,
            bytes_per_sec: None,
        }
    }
}

/// Which bytes a [`Cut`] counts, seen from the end it wraps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// The bytes this end writes to the peer.
    Out,
    /// The bytes the peer writes to this end.
    In,
}

/// Where a [`cut`] link drops: as soon as `at` bytes have gone
/// `direction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub direction: Direction,
    pub at: u64,
}

/// Wraps both directions of `link` in `latency`. Bytes are pipelined: a
/// write leaves the "wire" once the bytes ahead of it have (at the capped
/// rate) and arrives `one_way` later, however many writes are in flight.
/// Writes never block, as bytes handed to ssh don't: the wire is the queue.
pub fn delayed(link: Link, latency: Latency) -> Link {
    if latency.one_way.is_zero() && latency.bytes_per_sec.is_none() {
        return link;
    }
    wrap(link, latency, None, None)
}

/// A connected pair of links, `(ours, theirs)`, whose first end is
/// [`delayed`] by `latency` and drops as soon as `cut.at` bytes have gone
/// `cut.direction` from it, whether or not more follow.
///
/// The link drops at one moment, `T`: when the last of those bytes
/// arrives (at the capped rate, if any, and the latency). Until `T` both
/// directions carry traffic as usual, and bytes either way that arrive by
/// `T` are delivered. Anything that would arrive later is lost on the wire,
/// as are the bytes past `cut.at` that way. At `T` the connection
/// underneath closes both ways: each end reads the end of the link, the one
/// that was mid-frame with that frame cut short, and each end's writes
/// fail. Underneath is a socket pair, so the cut reaches the OS: a peer
/// blocked writing or reading wakes, and so does this end's relay, even if
/// it is blocked writing to a peer that has stopped reading.
pub fn cut(latency: Latency, cut: Cut) -> io::Result<(Link, Link)> {
    let (ours, theirs) = socket::pair()?;
    // The pump writes in short attempts, so a full socket can't keep it
    // from the cut.
    ours.set_write_timeout(Some(PATIENCE))?;
    let closer = ours.try_clone()?;
    let ours = Link::new(ours.try_clone()?, ours);
    let theirs = Link::new(theirs.try_clone()?, theirs);
    Ok((wrap(ours, latency, Some(cut), Some(closer)), theirs))
}

/// The connection under a [`cut`] link. A Unix-domain pair where there is
/// one: a send lands in the peer's queue at once, so closing this end with
/// inbound bytes unread (which makes TCP reset the connection and drop what
/// it hasn't sent yet) can't lose what was delivered.
#[cfg(unix)]
mod socket {
    pub(super) use std::os::unix::net::UnixStream as Socket;

    pub(super) fn pair() -> std::io::Result<(Socket, Socket)> {
        Socket::pair()
    }
}

/// A loopback TCP pair elsewhere.
#[cfg(not(unix))]
mod socket {
    use std::io;
    pub(super) use std::net::TcpStream as Socket;
    use std::net::{Ipv4Addr, TcpListener};

    pub(super) fn pair() -> io::Result<(Socket, Socket)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let ours = Socket::connect(listener.local_addr()?)?;
        let theirs = loop {
            // Anyone else who connects meanwhile is turned away.
            let (theirs, from) = listener.accept()?;
            if from == ours.local_addr()? {
                break theirs;
            }
        };
        ours.set_nodelay(true)?;
        theirs.set_nodelay(true)?;
        Ok((ours, theirs))
    }
}

/// How long one write to a [`cut`] link's socket waits before the pump
/// looks again whether the cut has come.
const PATIENCE: Duration = Duration::from_millis(5);

fn wrap(link: Link, latency: Latency, cut: Option<Cut>, closer: Option<socket::Socket>) -> Link {
    let wire = Wire {
        latency,
        busy_until: None,
    };
    let limit = |d| cut.filter(|c| c.direction == d).map(|c| c.at);
    let (to_reader, reader_rx) = mpsc::channel::<Msg>();
    let (to_writer, writer_rx) = mpsc::channel::<Msg>();
    let ends = Ends {
        cut_at: Arc::new(Mutex::new(None)),
        closer: Arc::new(Mutex::new(closer)),
        to_reader,
        to_writer,
    };
    if cut.is_some_and(|c| c.at == 0) {
        ends.sever(Instant::now());
    }
    Link {
        reader: Box::new(DelayedReader::new(
            link.reader,
            wire,
            limit(Direction::In),
            reader_rx,
            ends.clone(),
        )),
        writer: Box::new(DelayedWriter::new(
            link.writer,
            wire,
            limit(Direction::Out),
            writer_rx,
            ends,
        )),
        child: link.child,
    }
}

/// When bytes put on the wire now arrive: once the bytes queued ahead have
/// gone, plus the latency.
#[derive(Clone, Copy)]
struct Wire {
    latency: Latency,
    busy_until: Option<Instant>,
}

impl Wire {
    fn arrival(&mut self, len: usize) -> Instant {
        let now = Instant::now();
        let Some(rate) = self.latency.bytes_per_sec else {
            return now + self.latency.one_way;
        };
        let start = self.busy_until.map_or(now, |b| b.max(now));
        let sent = start + Duration::from_secs_f64(len as f64 / rate);
        self.busy_until = Some(sent);
        sent + self.latency.one_way
    }
}

/// What crosses a relay's channel.
enum Msg {
    /// Bytes, and when they arrive.
    Bytes(Instant, Vec<u8>),
    /// A cut was scheduled: look at when.
    Cut,
    /// Nothing more comes this way: the writer was dropped, or the peer
    /// closed.
    Closed,
}

/// What a cut reaches: both halves of the wrapped end, and the connection
/// under them.
#[derive(Clone)]
struct Ends {
    /// When the link drops, once a cut is scheduled: nothing arriving after
    /// it is delivered either way.
    cut_at: Arc<Mutex<Option<Instant>>>,
    /// The connection under a [`cut`] link, closed by the writer's pump.
    closer: Arc<Mutex<Option<socket::Socket>>>,
    to_reader: mpsc::Sender<Msg>,
    to_writer: mpsc::Sender<Msg>,
}

impl Ends {
    /// Schedules the link to drop at `at` (or keeps an earlier time).
    fn sever(&self, at: Instant) {
        {
            let mut cut_at = self.cut_at.lock().unwrap_or_else(PoisonError::into_inner);
            *cut_at = Some(cut_at.map_or(at, |t| t.min(at)));
        }
        let _ = self.to_reader.send(Msg::Cut);
        let _ = self.to_writer.send(Msg::Cut);
    }

    fn cut_at(&self) -> Option<Instant> {
        *self.cut_at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the link has dropped: its cut is scheduled and has come.
    fn dropped(&self) -> bool {
        self.cut_at().is_some_and(|t| Instant::now() >= t)
    }

    /// Waits for bytes arriving at `at`: true when they arrive, false if
    /// the link drops first and they are lost.
    fn arrives(&self, at: Instant) -> bool {
        loop {
            if self.cut_at().is_some_and(|t| at > t) {
                return false;
            }
            if Instant::now() >= at {
                return true;
            }
            thread::yield_now();
        }
    }

    /// The next message on `rx`: waits for one, or, once a cut is
    /// scheduled, only until it comes. `None` when nothing more will.
    fn next(&self, rx: &mpsc::Receiver<Msg>) -> Option<Msg> {
        loop {
            let msg = match self.cut_at() {
                None => rx.recv().ok(),
                Some(t) => rx
                    .recv_timeout(t.saturating_duration_since(Instant::now()))
                    .ok(),
            };
            match msg {
                // Woken to look at the cut: wait on, now until it comes.
                Some(Msg::Cut) => continue,
                Some(Msg::Closed) | None => return None,
                bytes => return bytes,
            }
        }
    }

    /// Shuts the connection under a cut link: both ways at a cut, which
    /// wakes a relay blocked reading it and lets it close, or only this
    /// end's writing when the writer is dropped.
    fn close(&self, how: Shutdown) {
        let mut closer = self.closer.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stream) = closer.as_ref() {
            let _ = stream.shutdown(how);
        }
        if how == Shutdown::Both {
            closer.take();
        }
    }
}

/// Waits until `t` by yielding, not sleeping: on the Mac the spike was
/// measured on, `thread::sleep(5 ms)` took 40 ms under load (timer
/// coalescing), which would inflate every injected delay eightfold. The
/// relay threads spin only while bytes are in flight.
fn spin_until(t: Instant) {
    while Instant::now() < t {
        thread::yield_now();
    }
}

/// Writes all of `bytes` to `inner`, retrying a write that timed out
/// ([`PATIENCE`]) until the link drops.
fn write_until_dropped(inner: &mut dyn Write, mut bytes: &[u8], ends: &Ends) -> io::Result<()> {
    while !bytes.is_empty() {
        match inner.write(bytes) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => bytes = &bytes[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                if ends.dropped() {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
            }
            Err(e) => return Err(e),
        }
    }
    inner.flush()
}

struct DelayedWriter {
    tx: Option<mpsc::Sender<Msg>>,
    pump: Option<thread::JoinHandle<()>>,
    wire: Wire,
    /// What may still go before an outward cut.
    limit: Option<u64>,
    ends: Ends,
}

impl DelayedWriter {
    /// Writes what `rx` carries to `inner` as it arrives, until the link
    /// drops; then closes the connection under a cut link both ways. When
    /// the writer is dropped it closes only `inner`, so the peer reads the
    /// end of the link.
    fn new(
        mut inner: Box<dyn Write + Send>,
        wire: Wire,
        limit: Option<u64>,
        rx: mpsc::Receiver<Msg>,
        ends: Ends,
    ) -> DelayedWriter {
        let tx = ends.to_writer.clone();
        let pumping = ends.clone();
        let pump = thread::spawn(move || {
            while let Some(Msg::Bytes(at, bytes)) = pumping.next(&rx) {
                if !pumping.arrives(at)
                    || write_until_dropped(&mut inner, &bytes, &pumping).is_err()
                {
                    break;
                }
            }
            drop(inner);
            match pumping.cut_at() {
                Some(at) => {
                    spin_until(at);
                    pumping.close(Shutdown::Both);
                }
                None => pumping.close(Shutdown::Write),
            }
        });
        DelayedWriter {
            tx: Some(tx),
            pump: Some(pump),
            wire,
            limit,
            ends,
        }
    }
}

impl Write for DelayedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.ends.dropped() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        // Past an outward cut's bytes, nothing more goes: it's lost on the
        // wire until the link drops.
        let go = self
            .limit
            .map_or(buf.len(), |left| buf.len().min(left as usize));
        if go == 0 && self.limit.is_some() {
            return Ok(buf.len());
        }
        let tx = self.tx.as_ref().ok_or(io::ErrorKind::BrokenPipe)?;
        // Stamped by what goes alone: bytes past the cut take no time.
        let at = self.wire.arrival(go);
        tx.send(Msg::Bytes(at, buf[..go].to_vec()))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        if let Some(left) = self.limit.as_mut() {
            *left -= go as u64;
            if *left == 0 {
                self.ends.sever(at);
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for DelayedWriter {
    fn drop(&mut self) {
        // Closing the channel lets the pump deliver what's in flight and
        // then close the pipe. The cut's own sender would keep it open, so
        // the pump is told to finish.
        self.tx.take();
        let _ = self.ends.to_writer.send(Msg::Closed);
        if let Some(p) = self.pump.take() {
            let _ = p.join();
        }
    }
}

struct DelayedReader {
    rx: mpsc::Receiver<Msg>,
    ends: Ends,
    pending: Vec<u8>,
    at: usize,
    /// The link was cut: every read is the end.
    ended: bool,
}

impl DelayedReader {
    /// Relays what `inner` gives into `rx`'s channel, stamped with its
    /// arrival, until the link drops or the peer closes. Past `limit` bytes
    /// it relays only up to it and schedules the cut for when those arrive.
    /// Closing the connection under a cut link wakes it if it's blocked
    /// reading.
    fn new(
        mut inner: Box<dyn Read + Send>,
        mut wire: Wire,
        mut limit: Option<u64>,
        rx: mpsc::Receiver<Msg>,
        ends: Ends,
    ) -> DelayedReader {
        let relaying = ends.clone();
        thread::spawn(move || {
            let tx = relaying.to_reader.clone();
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                if relaying.dropped() {
                    return;
                }
                let mut n = match inner.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        // The peer closed, or the cut closed the
                        // connection: the reader sees the end.
                        let _ = tx.send(Msg::Closed);
                        return;
                    }
                    Ok(n) => n,
                };
                let cut = limit.is_some_and(|left| n as u64 >= left);
                if let Some(left) = limit.as_mut() {
                    n = n.min(*left as usize);
                    *left -= n as u64;
                }
                let arrival = wire.arrival(n);
                if n > 0 && tx.send(Msg::Bytes(arrival, buf[..n].to_vec())).is_err() {
                    return;
                }
                if cut {
                    relaying.sever(arrival);
                    return;
                }
            }
        });
        DelayedReader {
            rx,
            ends,
            pending: Vec::new(),
            at: 0,
            ended: false,
        }
    }
}

impl Read for DelayedReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at == self.pending.len() {
            if self.ended {
                return Ok(0);
            }
            match self.ends.next(&self.rx) {
                Some(Msg::Bytes(at, bytes)) if self.ends.arrives(at) => {
                    self.pending = bytes;
                    self.at = 0;
                }
                // The end, or bytes still on the wire when the link
                // dropped: lost.
                _ => {
                    self.ended = true;
                    return Ok(0);
                }
            }
        }
        let n = out.len().min(self.pending.len() - self.at);
        out[..n].copy_from_slice(&self.pending[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
