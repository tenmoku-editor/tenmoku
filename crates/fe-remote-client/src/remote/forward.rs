//! [`Forwards`]: a window's forwarded ports (D § 8; design § 6), through
//! the protocol rather than `ssh -L`, so they work over any transport.
//!
//! Each forward listens on `127.0.0.1:<port>` here, and nothing of it ever
//! binds another address (D § 8, "Bind scope"): the port asked for when
//! it's free, else the next free one, which [`Forward::local`] reports.
//! Each connection the listener accepts sends `Open{Tcp{host: "127.0.0.1",
//! port}}` on channel 0, gets a bulk channel of its own (D § 2.4), and is
//! relayed both ways over it until either side closes.
//!
//! The listeners follow the window's [`Conn`], not its link (design § 6,
//! "Lifetime"): when the link drops, the connections drop with it, and the
//! listeners stay, failing new connections until the next link comes.
//! [`Conn::disconnected`] removes them all, as do [`Forwards::stop`] for
//! one and dropping the [`Forwards`] when the window closes; each takes
//! the connections still opening with it. The ports `remote.ports`
//! declares are forwarded on every connect: when the [`Forwards`] is made,
//! and on each next connection, which also retries one that couldn't
//! listen before.

use super::conn::{Attempt, Conn, Epoch, Failed, Watcher};
use super::fs::{ended, mux_failed};
use super::wire;
use fe_remote_proto::{ControlOp, Event, OpenTarget, Opened, Relay, chan, relay};
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::str::FromStr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(test)]
mod tests;

/// The address every forward reaches on the host (D § 8).
const HOST_LOOPBACK: &str = "127.0.0.1";

/// How long an accept that failed (out of descriptors, say) waits before
/// the next, so a listener that can't accept doesn't spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// How long the probe of a port waits for whatever listens there to
/// answer. On loopback a closed port refuses at once.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// How often a listener that can't be woken looks whether it was closed:
/// off Linux, where a listening socket's shutdown doesn't end its accept.
#[cfg(not(target_os = "linux"))]
const ACCEPT_POLL: Duration = super::conn::STOP_POLL;

/// One port to forward: the host's, and the local one asked for. `3000` is
/// the same port at both ends; `"5432:15432"` is the host's port, then the
/// local one, as `remote.ports` writes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PortSpec {
    pub host: u16,
    pub local: u16,
}

impl PortSpec {
    /// The same port at both ends.
    pub fn same(port: u16) -> PortSpec {
        PortSpec {
            host: port,
            local: port,
        }
    }
}

impl From<u16> for PortSpec {
    fn from(port: u16) -> PortSpec {
        PortSpec::same(port)
    }
}

/// Why a [`PortSpec`] didn't parse.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} isn't a port (3000) or a host port and a local one (5432:15432)")]
pub struct BadPortSpec(pub String);

impl FromStr for PortSpec {
    type Err = BadPortSpec;

    /// `3000`, or `5432:15432`; each port 1–65535.
    fn from_str(text: &str) -> Result<PortSpec, BadPortSpec> {
        let bad = || BadPortSpec(text.to_string());
        // Written plainly: no sign, no leading zero, no space, and not 0.
        let port = |p: &str| match p.parse::<u16>() {
            Ok(n) if n != 0 && n.to_string() == p => Ok(n),
            _ => Err(bad()),
        };
        match text.split_once(':') {
            None => port(text).map(PortSpec::same),
            Some((host, local)) => Ok(PortSpec {
                host: port(host)?,
                local: port(local)?,
            }),
        }
    }
}

impl fmt::Display for PortSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host == self.local {
            write!(f, "{}", self.host)
        } else {
            write!(f, "{}:{}", self.host, self.local)
        }
    }
}

/// Where a forward came from, for the Ports tab's Source column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardSource {
    /// `remote.ports`: forwarded on every connect.
    Settings,
    /// Forward a Port…: until it's stopped or the window disconnects.
    Added,
}

/// A forward that is listening.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forward {
    /// The port on the host each connection reaches.
    pub host_port: u16,
    /// The local port asked for.
    pub requested: u16,
    /// Where it listens: `127.0.0.1`, at `requested` when that was free,
    /// else the next free port.
    pub local: SocketAddr,
    pub source: ForwardSource,
}

impl Forward {
    /// The port asked for was in use, so it listens on another ("5173 was
    /// in use").
    pub fn moved(&self) -> bool {
        self.local.port() != self.requested
    }
}

/// A `remote.ports` entry that couldn't listen on this connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unbound {
    pub spec: PortSpec,
    pub error: String,
}

/// A window's forwarded ports, over its [`Conn`]. Dropping it removes them.
pub struct Forwards {
    shared: Arc<Shared>,
    /// Keeps the conn's watch on this alive.
    _watcher: Arc<Watcher>,
}

struct Shared {
    conn: Conn,
    state: Mutex<State>,
}

struct State {
    /// `remote.ports`.
    settings: Vec<PortSpec>,
    listeners: Vec<Listener>,
    /// The settings ports that couldn't listen on the last connect.
    unbound: Vec<Unbound>,
    /// The conn as this last followed it; `None` before the first look.
    seen: Option<Epoch>,
    /// Dropped: nothing more listens.
    closed: bool,
}

/// One forward's listener: the thread that accepts on it, and its
/// connections.
struct Listener {
    forward: Forward,
    conns: Arc<Conns>,
    /// The listening socket, for ending the accept by shutting it.
    #[cfg(target_os = "linux")]
    socket: TcpStream,
    thread: Option<JoinHandle<()>>,
}

/// A listener's connections: those still opening, and those relayed.
#[derive(Default)]
struct Conns {
    state: Mutex<ConnsState>,
}

#[derive(Default)]
struct ConnsState {
    /// The listener is closing: nothing more is accepted or opened.
    stopped: bool,
    next: u64,
    opening: Vec<Opening>,
    relays: Vec<Relay>,
}

/// A connection whose `Open` hasn't come back.
struct Opening {
    id: u64,
    /// For dropping the connection at a stop.
    tcp: TcpStream,
}

impl Forwards {
    /// The forwards of the window `conn` connects, starting with the
    /// `remote.ports` entries in `settings`, which come back on every
    /// connect. One that can't listen is in [`Forwards::unbound`].
    pub fn new(conn: Conn, settings: Vec<PortSpec>) -> Forwards {
        let shared = Arc::new(Shared {
            conn: conn.clone(),
            state: Mutex::new(State {
                settings,
                listeners: Vec::new(),
                unbound: Vec::new(),
                seen: None,
                closed: false,
            }),
        });
        let weak = Arc::downgrade(&shared);
        let watcher: Arc<Watcher> = Arc::new(move || {
            if let Some(shared) = weak.upgrade() {
                shared.sync();
            }
        });
        conn.watch(&watcher);
        shared.sync();
        Forwards {
            shared,
            _watcher: watcher,
        }
    }

    /// Forwards `spec.host` (Forward a Port…), until [`Forwards::stop`] or
    /// a disconnect. A port forwarded already stays as it is.
    pub fn forward(&self, spec: PortSpec) -> io::Result<Forward> {
        let mut st = self.shared.lock();
        if st.closed || self.shared.conn.epoch().disconnected {
            return Err(super::LinkError::Disconnected.into());
        }
        if let Some(l) = st
            .listeners
            .iter()
            .find(|l| l.forward.host_port == spec.host)
        {
            return Ok(l.forward.clone());
        }
        let listener = self.shared.listen(spec, ForwardSource::Added, &[])?;
        let forward = listener.forward.clone();
        st.listeners.push(listener);
        Ok(forward)
    }

    /// Stops forwarding `host_port`: its listener closes, and so do its
    /// connections. False if it wasn't forwarded.
    pub fn stop(&self, host_port: u16) -> bool {
        let mut st = self.shared.lock();
        let Some(i) = (st.listeners.iter()).position(|l| l.forward.host_port == host_port) else {
            return false;
        };
        st.listeners.remove(i).shut();
        true
    }

    /// The forwards listening now, in the order they were made.
    pub fn list(&self) -> Vec<Forward> {
        let st = self.shared.lock();
        st.listeners.iter().map(|l| l.forward.clone()).collect()
    }

    /// The `remote.ports` entries that couldn't listen on this connect.
    pub fn unbound(&self) -> Vec<Unbound> {
        self.shared.lock().unbound.clone()
    }

    /// The connections a forward is relaying now, by their channels.
    pub fn connections(&self, host_port: u16) -> Vec<u16> {
        let st = self.shared.lock();
        let Some(l) = st
            .listeners
            .iter()
            .find(|l| l.forward.host_port == host_port)
        else {
            return Vec::new();
        };
        let mut cs = l.conns.lock();
        cs.relays.retain(|r| !r.finished());
        cs.relays.iter().map(Relay::chan).collect()
    }

    /// The connections a forward has accepted whose `Open` hasn't come
    /// back yet.
    pub fn opening(&self, host_port: u16) -> usize {
        let st = self.shared.lock();
        (st.listeners.iter())
            .find(|l| l.forward.host_port == host_port)
            .map_or(0, |l| l.conns.lock().opening.len())
    }
}

impl Drop for Forwards {
    /// The window closed: every listener and connection closes.
    fn drop(&mut self) {
        let mut st = self.shared.lock();
        st.closed = true;
        for listener in st.listeners.drain(..) {
            listener.shut();
        }
    }
}

impl fmt::Debug for Forwards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Forwards")
            .field("forwards", &self.list())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Follows the conn: a disconnect removes every listener, even one a
    /// reconnect has followed by now, and each next connection forwards
    /// the settings ports that aren't listening.
    fn sync(self: &Arc<Self>) {
        let mut st = self.lock();
        if st.closed {
            return;
        }
        // Read under this lock, so changes told at once settle in turn.
        let now = self.conn.epoch();
        let seen = st.seen.replace(now);
        if seen == Some(now) {
            return;
        }
        let disconnect = seen.is_some_and(|seen| seen.disconnects != now.disconnects);
        if disconnect || now.disconnected {
            for listener in st.listeners.drain(..) {
                listener.shut();
            }
        }
        let connect = seen.is_none_or(|seen| seen.generation != now.generation) || disconnect;
        if now.disconnected || !connect {
            return;
        }
        st.unbound.clear();
        // A setting naming a local port other than the host's binds before
        // those that scan upward from the same port, so a fallback never
        // takes a port another setting names; the order reported stays the
        // settings'.
        let settings = st.settings.clone();
        let mut order: Vec<usize> = (0..settings.len()).collect();
        order.sort_by_key(|&i| settings[i].local == settings[i].host);
        let mut bound: Vec<(usize, Result<Listener, Unbound>)> = Vec::new();
        for i in order {
            let spec = settings[i];
            if st
                .listeners
                .iter()
                .any(|l| l.forward.host_port == spec.host)
                || bound
                    .iter()
                    .any(|(_, r)| r.as_ref().is_ok_and(|l| l.forward.host_port == spec.host))
            {
                continue;
            }
            let avoid: Vec<u16> = (settings.iter().enumerate())
                .filter(|&(j, other)| j != i && other.host != spec.host)
                .map(|(_, other)| other.local)
                .collect();
            let result = self
                .listen(spec, ForwardSource::Settings, &avoid)
                .map_err(|e| Unbound {
                    spec,
                    error: e.to_string(),
                });
            bound.push((i, result));
        }
        bound.sort_by_key(|(i, _)| *i);
        for (_, result) in bound {
            match result {
                Ok(listener) => st.listeners.push(listener),
                Err(unbound) => st.unbound.push(unbound),
            }
        }
    }

    /// Listens for `spec` and starts accepting.
    ///
    /// A fallback scan passes over the `avoid` ports, those other settings ask for.
    fn listen(&self, spec: PortSpec, source: ForwardSource, avoid: &[u16]) -> io::Result<Listener> {
        let listener = bind_from(spec.local, avoid)?;
        let local = listener.local_addr()?;
        #[cfg(target_os = "linux")]
        let socket = TcpStream::from(std::os::fd::OwnedFd::from(listener.try_clone()?));
        #[cfg(not(target_os = "linux"))]
        listener.set_nonblocking(true)?;
        let conns = Arc::new(Conns::default());
        let accepting = Accepting {
            conn: self.conn.clone(),
            port: spec.host,
            conns: conns.clone(),
        };
        let thread = thread::Builder::new()
            .name(format!("remote-forward-{}", spec.host))
            .spawn(move || accepting.run(listener))?;
        Ok(Listener {
            forward: Forward {
                host_port: spec.host,
                requested: spec.local,
                local,
                source,
            },
            conns,
            #[cfg(target_os = "linux")]
            socket,
            thread: Some(thread),
        })
    }
}

impl Listener {
    /// Closes the listener, waiting for it to let go of the port, and its
    /// connections, those still opening included.
    fn shut(mut self) {
        self.conns.stop();
        // Shutting a listening socket ends its accept on Linux, with no
        // new descriptor needed; elsewhere the accept looks every
        // ACCEPT_POLL.
        #[cfg(target_os = "linux")]
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Conns {
    fn lock(&self) -> MutexGuard<'_, ConnsState> {
        lock(&self.state)
    }

    fn stopped(&self) -> bool {
        self.lock().stopped
    }

    /// Nothing more is accepted or opened; the connections opening drop,
    /// and the relayed ones close. An `Open` in flight runs to its end, and
    /// the channel it brings is closed (see [`Accepting::opened`]).
    fn stop(&self) {
        let mut cs = self.lock();
        cs.stopped = true;
        for opening in cs.opening.drain(..) {
            let _ = opening.tcp.shutdown(std::net::Shutdown::Both);
        }
        for relay in cs.relays.drain(..) {
            relay.close();
        }
    }
}

/// What a listener's thread needs.
struct Accepting {
    conn: Conn,
    port: u16,
    conns: Arc<Conns>,
}

impl Accepting {
    fn run(self, listener: TcpListener) {
        let me = Arc::new(self);
        loop {
            let accepted = listener.accept();
            if me.conns.stopped() {
                return;
            }
            match accepted {
                Ok((tcp, _)) => me.take(tcp),
                #[cfg(not(target_os = "linux"))]
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(ACCEPT_POLL),
                Err(e) if is_transient(&e) => {}
                Err(_) => thread::sleep(ACCEPT_BACKOFF),
            }
        }
    }

    /// Registers `tcp` as opening, so a stop drops it, and opens it on a
    /// thread of its own: each open waits a round trip, and a browser's
    /// parallel connections open in parallel.
    fn take(self: &Arc<Self>, tcp: TcpStream) {
        #[cfg(not(target_os = "linux"))]
        if tcp.set_nonblocking(false).is_err() {
            return;
        }
        let Ok(clone) = tcp.try_clone() else {
            return;
        };
        let id = {
            let mut cs = self.conns.lock();
            if cs.stopped {
                return;
            }
            let id = cs.next;
            cs.next += 1;
            cs.opening.push(Opening { id, tcp: clone });
            id
        };
        let opening = self.clone();
        let spawned = thread::Builder::new()
            .name(format!("remote-forward-open-{}", self.port))
            .spawn(move || opening.open(id, tcp));
        if spawned.is_err() {
            // The connection went with the thread: it's dropped.
            self.conns.lock().opening.retain(|o| o.id != id);
        }
    }

    /// Opens a channel to the host's port and relays `tcp` over it. On a
    /// stop, a lost link, or any failure, `tcp` is dropped.
    fn open(&self, id: u64, tcp: TcpStream) {
        let relayed = self.opened().and_then(|stream| {
            let _ = tcp.set_nodelay(true);
            relay(stream, tcp).ok()
        });
        let mut cs = self.conns.lock();
        cs.opening.retain(|o| o.id != id);
        let Some(relay) = relayed else {
            return;
        };
        if cs.stopped {
            // Stopped as it opened.
            relay.close();
            return;
        }
        cs.relays.retain(|r| !r.finished());
        cs.relays.push(relay);
    }

    /// Sends the `Open` and waits for its channel (D § 8, § 2.4): `None` if
    /// it fails, or if a stop came meanwhile.
    ///
    /// A stop doesn't cancel the `Open`. A cancel that reached the host
    /// after its `Opened` was queued would drop that reply unsent, leaving
    /// the host relaying a channel this side never learns of. So the
    /// `Open` runs to its end (at most the host's connect timeout), and a
    /// channel it brings after a stop is claimed and dropped at once, which
    /// ends the host's connection too.
    fn opened(&self) -> Option<fe_remote_proto::Stream> {
        // Sent under the lock, so a stop that comes first sends nothing.
        let opening = {
            let cs = self.conns.lock();
            if cs.stopped {
                return None;
            }
            open_tcp(&self.conn, self.port).ok()?
        };
        let (stream, _) = opening.wait(&self.conn).ok()?;
        if self.conns.stopped() {
            return None;
        }
        Some(stream)
    }
}

/// An `Open{Tcp}` sent: [`TcpOpening::wait`] claims the channel it brings.
pub(crate) struct TcpOpening {
    reply: fe_remote_proto::Stream,
    /// The connection it went on.
    generation: u64,
}

/// Sends `Open{Tcp{host: "127.0.0.1", port}}` on channel 0 of the
/// connection now (D § 8): a connection from the host to its loopback
/// `port`, relayed over a channel of its own. A forward's connections and
/// a debug adapter's (D § 5) open this way.
pub(crate) fn open_tcp(conn: &Conn, port: u16) -> io::Result<TcpOpening> {
    let open = ControlOp::Open(OpenTarget::Tcp {
        host: HOST_LOOPBACK.into(),
        port,
    });
    let attempt = conn.live()?;
    let reply = (attempt.mux().request(chan::CONTROL, &open)).map_err(|e| match mux_failed(e) {
        Failed::Io(error) => error,
        Failed::Lost => attempt.lost(),
    })?;
    Ok(TcpOpening {
        reply,
        generation: attempt.generation,
    })
}

impl TcpOpening {
    /// Waits for the host's answer and claims the channel, as a bulk one
    /// (D § 2.4), with the connection it's on. Fails with
    /// [`TcpFailed::Refused`] when the host couldn't connect, and otherwise
    /// with a [`super::LinkError`] when the link went first.
    ///
    /// The connection isn't held while the reply is awaited: a disconnect
    /// lets it go, and the reply ends with the link. The channel is the
    /// link's the `Open` went on, or nobody's.
    pub(crate) fn wait(
        mut self,
        conn: &Conn,
    ) -> Result<(fe_remote_proto::Stream, Attempt), TcpFailed> {
        let lost = || TcpFailed::Other(super::LinkError::Lost(fe_remote_proto::Lost::Eof).into());
        let mut opened = None;
        loop {
            match self.reply.recv() {
                Some(Event::Data(bytes)) => {
                    let body = self.reply.decode::<Opened>(&bytes);
                    opened = Some(body.map_err(wire::invalid).map_err(TcpFailed::Other)?);
                }
                Some(Event::End(status)) => match ended(status) {
                    Ok(()) => break,
                    Err(Failed::Io(error)) => return Err(TcpFailed::Refused(error)),
                    Err(Failed::Lost) => return Err(lost()),
                },
                None => return Err(lost()),
            }
        }
        let Opened { chan } = opened
            .ok_or_else(|| TcpFailed::Other(wire::invalid("an Open that named no channel")))?;
        let attempt = conn.live().map_err(TcpFailed::Other)?;
        if attempt.generation != self.generation {
            return Err(lost());
        }
        let mux = attempt.mux();
        let stream = mux.stream(chan).map_err(|e| {
            TcpFailed::Other(match mux_failed(e) {
                Failed::Io(error) => error,
                Failed::Lost => attempt.lost(),
            })
        })?;
        mux.set_bulk(chan, true);
        Ok((stream, attempt))
    }
}

/// Why an `Open{Tcp}` brought no channel.
#[derive(Debug)]
pub(crate) enum TcpFailed {
    /// The host's connect failed: nothing accepted the connection on that
    /// port then (refused, or a full backlog's timeout).
    Refused(io::Error),
    /// The link went, or the reply made no sense.
    Other(io::Error),
}

impl TcpFailed {
    pub(crate) fn refused(&self) -> bool {
        matches!(self, TcpFailed::Refused(_))
    }
}

impl From<TcpFailed> for io::Error {
    fn from(failed: TcpFailed) -> io::Error {
        match failed {
            TcpFailed::Refused(error) | TcpFailed::Other(error) => error,
        }
    }
}

fn is_transient(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted
    )
}

/// A listener on `127.0.0.1` at `port` if it's free, else at the next free
/// port, up to 65535, passing over the ports in `avoid`.
fn bind_from(port: u16, avoid: &[u16]) -> io::Result<TcpListener> {
    for p in port..=u16::MAX {
        if held(p) || (p != port && avoid.contains(&p)) {
            continue;
        }
        match TcpListener::bind((Ipv4Addr::LOCALHOST, p)) {
            Ok(listener) => return Ok(listener),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!("ports {port}–{} are all in use on this machine", u16::MAX),
    ))
}

/// Something here takes connections to loopback at `port` that this
/// listener wouldn't get: asked by connecting, so the probe never listens
/// anywhere.
///
/// - `::1`, everywhere: `localhost` may reach it before `127.0.0.1`, and a
///   program bound only there doesn't stop a bind of `127.0.0.1`.
/// - `127.0.0.1`, off Linux: there `SO_REUSEADDR` (which std sets) lets a
///   bind of `127.0.0.1` sit beside a program bound to every address. On
///   Linux the bind itself is refused then, so no probe is needed, and
///   none touches the program.
fn held(port: u16) -> bool {
    let mut addrs = vec![SocketAddr::from((Ipv6Addr::LOCALHOST, port))];
    if cfg!(not(target_os = "linux")) {
        addrs.push(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
    }
    addrs.iter().any(
        |addr| match TcpStream::connect_timeout(addr, PROBE_TIMEOUT) {
            Ok(_) => true,
            // Something is there, but slow to take it: a full backlog.
            Err(e) => e.kind() == io::ErrorKind::TimedOut,
        },
    )
}
