//! `Open{Tcp}` (D § 8, § 2.4): a connection to one of this host's loopback
//! ports, relayed over a fresh bulk channel. The client's forwards open one
//! per connection their listeners accept, and debug adapters' TCP ports
//! will too (D § 5).
//!
//! Only a loopback address is opened (`127.0.0.1`, or any of `127/8`, or
//! `::1`): a forward reaches what listens on the host itself, and the
//! session is no proxy onto the host's network. A name, even `localhost`,
//! is refused, so what is reached doesn't hang on the host's resolver.
//!
//! The connections belong to the link: one that is lost drops them, and a
//! client that comes back opens new ones.

use fe_remote_proto::{
    Incoming, IoError, IoKind, Mux, MuxError, Opened, ResumableStream, Status, chan, relay,
};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

/// How long a connect to a loopback port may take: the host's own kernel
/// answers at once, unless the port's backlog is full.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The dynamic channels one link hands out, in turn, to forwarded
/// connections and ptys alike. A channel carries one
/// stream for the life of the link, so they aren't reused: a link runs out
/// after 65,472 connections, and a reconnect starts again, passing over
/// the channels of the resumable ptys it resumed.
pub(crate) struct Channels {
    next: AtomicU32,
}

impl Channels {
    pub(crate) fn new() -> Channels {
        Channels {
            next: AtomicU32::new(u32::from(chan::FIRST_DYNAMIC)),
        }
    }

    /// Claims the next free channel's stream, sized as bulk if `bulk`
    /// (D § 2.4).
    pub(crate) fn claim(&self, mux: &Mux, bulk: bool) -> Result<fe_remote_proto::Stream, Status> {
        self.claim_with(mux, bulk, |chan| mux.stream(chan))
    }

    /// Claims the next free channel as a resumable stream that keeps up to
    /// `cap` bytes to send while the link is down (D § 7).
    pub(crate) fn claim_resumable(&self, mux: &Mux, cap: usize) -> Result<ResumableStream, Status> {
        self.claim_with(mux, false, |chan| mux.resumable(chan, cap))
    }

    fn claim_with<T>(
        &self,
        mux: &Mux,
        bulk: bool,
        make: impl Fn(u16) -> Result<T, MuxError>,
    ) -> Result<T, Status> {
        loop {
            let next = self.next.fetch_add(1, Ordering::Relaxed);
            let Ok(chan) = u16::try_from(next) else {
                return Err(error(
                    IoKind::Other,
                    "this link has used all its channels; reconnect to open more".into(),
                ));
            };
            match make(chan) {
                Ok(stream) => {
                    mux.set_bulk(chan, bulk);
                    return Ok(stream);
                }
                // The client sent on it first, or a resumed stream holds
                // it: it's no use to a new stream.
                Err(MuxError::Taken(_) | MuxError::Spent(_)) => continue,
                Err(e) => return Err(error(IoKind::Other, e.to_string())),
            }
        }
    }
}

/// Answers `Open{Tcp{host, port}}` on a thread of its own, so the connect
/// holds up no other request.
pub(crate) fn open(
    mux: &Arc<Mux>,
    channels: &Arc<Channels>,
    incoming: Incoming,
    host: String,
    port: u16,
) {
    let Some(ip) = loopback(&host) else {
        let _ = incoming.stream.end(error(
            IoKind::Unsupported,
            format!(
                "this tenmoku-server opens only loopback addresses (127.0.0.1, ::1), \
                 not {host}:{port}"
            ),
        ));
        return;
    };
    let (mux, channels) = (mux.clone(), channels.clone());
    let spawned = thread::Builder::new()
        .name(format!("tcp-open-{port}"))
        .spawn(move || connect(&mux, &channels, incoming, SocketAddr::new(ip, port)));
    if let Err(e) = spawned {
        // The request went with the thread, and a request dropped
        // unanswered ends with an error.
        log!("can't open {host}:{port}: {e}");
    }
}

fn connect(mux: &Mux, channels: &Channels, incoming: Incoming, addr: SocketAddr) {
    let tcp = match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
        Ok(tcp) => tcp,
        Err(e) => {
            let _ = incoming.stream.end(Status::Error(IoError {
                kind: e.kind().into(),
                message: format!("can't connect to {addr}: {e}"),
            }));
            return;
        }
    };
    // What's relayed is often typed: nothing waits to fill a segment.
    let _ = tcp.set_nodelay(true);
    if incoming.stream.cancelled() {
        // The client gave up while this connected: no channel for it. (A
        // cancel that comes after the claim finds the channel's stream
        // dropped below, which ends it, and the client drops it too.)
        let _ = incoming.stream.end(Status::Cancelled);
        return;
    }
    let stream = match channels.claim(mux, true) {
        Ok(stream) => stream,
        Err(status) => {
            let _ = incoming.stream.end(status);
            return;
        }
    };
    let chan = stream.chan();
    if incoming.stream.send(&Opened { chan }).is_err() {
        // Cancelled, or the link is gone: the stream and the socket drop.
        return;
    }
    if incoming.stream.end(Status::Ok).is_err() {
        return;
    }
    if incoming.stream.cancelled() {
        // A cancel that came after `Opened` was queued may have dropped it
        // unsent, and then the client can't know the channel: it isn't
        // relayed. Fe-remote-client never cancels an `Open` for this
        // reason; it closes a channel it no longer wants instead.
        return;
    }
    if let Err(e) = relay(stream, tcp) {
        log!("can't relay {addr} on channel {chan}: {e}");
    }
}

/// `host` as a loopback address, if it is one.
fn loopback(host: &str) -> Option<IpAddr> {
    let ip: IpAddr = host.parse().ok()?;
    ip.is_loopback().then_some(ip)
}

fn error(kind: IoKind, message: String) -> Status {
    Status::Error(IoError { kind, message })
}
