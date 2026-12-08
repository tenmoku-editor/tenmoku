//! `Delayed` (D § 12): a link with injected one-way latency each way and,
//! optionally, a bandwidth cap, so the protocol can be measured as if over
//! a network; and the same link cut after a chosen byte, as a dropped
//! connection (D § 7). Ported from `tools/remote-spike/src/transport.rs`.

use crate::Link;
use std::io::{self, Cursor, Read, Write};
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
    let (reader, mut writer, to_wire) = wrap(link.reader, latency, None, None);
    writer.pump = Some(pump(link.writer, to_wire, writer.ends.clone()));
    Link {
        reader: Box::new(reader),
        writer: Box::new(writer),
        child: link.child,
    }
}

/// A connected pair of links, `(ours, theirs)`, whose first end is
/// [`delayed`] by `latency` and drops as soon as `cut.at` bytes have gone
/// `cut.direction` from it, whether or not more follow.
///
/// The link drops at one moment, `T`: when the last of those bytes
/// arrives (at the capped rate, if any, and the latency). Until `T` both
/// directions carry traffic as usual, and bytes either way that arrive by
/// `T` are delivered, including, under a bandwidth cap, the front of a
/// buffer still arriving then. Anything that would arrive later is lost on
/// the wire, as are the bytes past `cut.at` that way. At `T` the link closes both
/// ways: each end reads the end of it, the one that was mid-frame with that
/// frame cut short, and each end's writes fail.
///
/// This end's descriptors are all closed then, not only shut down: on
/// macOS a peer's write can still succeed while one is open. The relay's
/// goes as the shutdown wakes it, so a write at `T` itself may not fail
/// yet, but one soon after does.
///
/// What this end writes goes to the peer's reader through memory, stamped
/// with its arrival, so what the peer reads depends only on `T`: not on
/// when it reads, nor on any thread or socket buffer in between. What the
/// peer writes crosses a socket pair, so the cut reaches the OS: closed at
/// `T`, it wakes a peer blocked writing, and this end's relay.
pub fn cut(latency: Latency, cut: Cut) -> io::Result<(Link, Link)> {
    let (ours, theirs) = socket::pair()?;
    let closer = Arc::new(Mutex::new(Some(ours.try_clone()?)));
    let (reader, writer, to_peer) = wrap(Box::new(ours), latency, Some(cut), Some(closer));
    let peers = DelayedReader::of(to_peer, writer.ends.clone());
    Ok((Link::new(reader, writer), Link::new(peers, theirs)))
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

/// Both halves of a wrapped end reading `inner`, and what the writer sends,
/// for whoever carries it on.
fn wrap(
    inner: Box<dyn Read + Send>,
    latency: Latency,
    cut: Option<Cut>,
    closer: Option<Closer>,
) -> (DelayedReader, DelayedWriter, mpsc::Receiver<Msg>) {
    let wire = Wire {
        latency,
        busy_until: None,
    };
    let limit = |d| cut.filter(|c| c.direction == d).map(|c| c.at);
    let (to_reader, reader_rx) = mpsc::channel::<Msg>();
    let (to_writer, writer_rx) = mpsc::channel::<Msg>();
    let ends = Ends {
        cut_at: Arc::new(Mutex::new(None)),
        closer,
        to_reader,
        to_writer,
    };
    if cut.is_some_and(|c| c.at == 0) {
        ends.sever(Instant::now());
    }
    let reader = DelayedReader::new(inner, wire, limit(Direction::In), reader_rx, ends.clone());
    let writer = DelayedWriter {
        tx: Some(ends.to_writer.clone()),
        pump: None,
        wire,
        limit: limit(Direction::Out),
        ends,
    };
    (reader, writer, writer_rx)
}

/// When bytes put on the wire now arrive: once the bytes queued ahead have
/// gone, plus the latency.
#[derive(Clone, Copy)]
struct Wire {
    latency: Latency,
    busy_until: Option<Instant>,
}

impl Wire {
    fn arrival(&mut self, len: usize) -> Arrival {
        let now = Instant::now();
        let Some(rate) = self.latency.bytes_per_sec else {
            let at = now + self.latency.one_way;
            return Arrival {
                from: at,
                to: at,
                rate: None,
            };
        };
        let start = self.busy_until.map_or(now, |b| b.max(now));
        let sent = start + Duration::from_secs_f64(len as f64 / rate);
        self.busy_until = Some(sent);
        Arrival {
            from: start + self.latency.one_way,
            to: sent + self.latency.one_way,
            rate: Some(rate),
        }
    }
}

/// When a buffer arrives: byte by byte at `rate` from `from` to `to`, or,
/// with no cap, all at once.
#[derive(Clone, Copy)]
struct Arrival {
    from: Instant,
    to: Instant,
    rate: Option<f64>,
}

impl Arrival {
    /// How many of its `len` bytes have arrived by `t`.
    fn by(&self, t: Instant, len: usize) -> usize {
        if t >= self.to {
            return len;
        }
        self.rate.map_or(0, |rate| {
            let for_ = t.saturating_duration_since(self.from);
            len.min((for_.as_secs_f64() * rate) as usize)
        })
    }
}

/// What crosses a relay's channel.
enum Msg {
    /// Bytes, and when they arrive.
    Bytes(Arrival, Vec<u8>),
    /// A cut was scheduled: look at when.
    Cut,
    /// Nothing more comes this way: the writer was dropped, or the peer
    /// closed.
    Closed,
}

/// A second descriptor of this end's socket, until the cut takes it.
type Closer = Arc<Mutex<Option<socket::Socket>>>;

/// What a cut reaches: both halves of the wrapped end, and the connection
/// under them.
#[derive(Clone)]
struct Ends {
    /// When the link drops, once a cut is scheduled: nothing arriving after
    /// it is delivered either way.
    cut_at: Arc<Mutex<Option<Instant>>>,
    /// The socket under a [`cut`] link, closed at the cut. The only other
    /// descriptor of it is the relay's.
    closer: Option<Closer>,
    to_reader: mpsc::Sender<Msg>,
    to_writer: mpsc::Sender<Msg>,
}

impl Ends {
    /// Schedules the link to drop at `at` (or keeps an earlier time).
    fn sever(&self, at: Instant) {
        let first = {
            let mut cut_at = self.cut_at.lock().unwrap_or_else(PoisonError::into_inner);
            let first = cut_at.is_none();
            *cut_at = Some(cut_at.map_or(at, |t| t.min(at)));
            first
        };
        if let Some(closer) = self.closer.clone().filter(|_| first) {
            // A thread of its own: the close waits on nothing else.
            thread::spawn(move || {
                spin_until(at);
                let socket = closer.lock().unwrap_or_else(PoisonError::into_inner).take();
                // The shutdown wakes the relay, which drops its descriptor;
                // this one is dropped here, whoever still holds the link.
                if let Some(socket) = socket {
                    let _ = socket.shutdown(Shutdown::Both);
                }
            });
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

    /// Waits for `len` bytes on the wire: how many of them arrive, all of
    /// them unless the link drops first and the rest are lost. Losing even
    /// all of them is known only at the cut: the link is open until then.
    fn arrives(&self, arrival: Arrival, len: usize) -> usize {
        loop {
            let cut_at = self.cut_at().filter(|&t| t < arrival.to);
            let n = cut_at.map_or(len, |t| arrival.by(t, len));
            if Instant::now() >= cut_at.unwrap_or(arrival.to) {
                return n;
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

struct DelayedWriter {
    tx: Option<mpsc::Sender<Msg>>,
    pump: Option<thread::JoinHandle<()>>,
    wire: Wire,
    /// What may still go before an outward cut.
    limit: Option<u64>,
    ends: Ends,
}

/// Writes what `rx` carries to `inner` as it arrives, for a [`delayed`]
/// link; once the writer is dropped it closes `inner`, so the peer reads
/// the end of the link.
fn pump(
    mut inner: Box<dyn Write + Send>,
    rx: mpsc::Receiver<Msg>,
    ends: Ends,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        while let Some(Msg::Bytes(arrival, bytes)) = ends.next(&rx) {
            ends.arrives(arrival, bytes.len());
            if inner
                .write_all(&bytes)
                .and_then(|()| inner.flush())
                .is_err()
            {
                break;
            }
        }
    })
}

impl Write for DelayedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.ends.dropped() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        // An empty message would read as the end at the peer.
        if buf.is_empty() {
            return Ok(0);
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
        let arrival = self.wire.arrival(go);
        tx.send(Msg::Bytes(arrival, buf[..go].to_vec()))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        if let Some(left) = self.limit.as_mut() {
            *left -= go as u64;
            if *left == 0 {
                self.ends.sever(arrival.to);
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
        // Whoever carries the bytes on delivers what's in flight and then
        // ends. The cut's own sender would keep the channel open, so it's
        // told.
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
    pending: Cursor<Vec<u8>>,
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
                    relaying.sever(arrival.to);
                    return;
                }
            }
        });
        DelayedReader::of(rx, ends)
    }

    /// Reads what `rx` carries, as it arrives.
    fn of(rx: mpsc::Receiver<Msg>, ends: Ends) -> DelayedReader {
        DelayedReader {
            rx,
            ends,
            pending: Cursor::default(),
            ended: false,
        }
    }
}

impl Read for DelayedReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.pending.position() == self.pending.get_ref().len() as u64 {
            if self.ended {
                return Ok(0);
            }
            match self.ends.next(&self.rx) {
                Some(Msg::Bytes(arrival, mut bytes)) => {
                    // What's still on the wire when the link drops is
                    // lost.
                    let n = self.ends.arrives(arrival, bytes.len());
                    self.ended = n < bytes.len();
                    bytes.truncate(n);
                    self.pending = Cursor::new(bytes);
                }
                _ => self.ended = true,
            }
        }
        self.pending.read(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_arrives_byte_by_byte_at_its_rate() {
        let from = Instant::now();
        let ms = Duration::from_millis;
        let arrival = Arrival {
            from,
            to: from + ms(1000),
            rate: Some(1000.0),
        };
        for (t, n) in [(0, 0), (1, 1), (500, 500), (999, 999), (1000, 1000)] {
            assert_eq!(arrival.by(from + ms(t), 1000), n, "at {t} ms");
        }
        let whole = Arrival {
            from: from + ms(10),
            to: from + ms(10),
            rate: None,
        };
        assert_eq!(whole.by(from + ms(9), 8), 0);
        assert_eq!(whole.by(from + ms(10), 8), 8);
    }
}
