//! [`RemoteHost`]: fe-host's `FsHost`, `WatchHost` and `SearchHost` over
//! a connection to the host's tenmoku-server (D § 5: a remote window's
//! `HostSet` is `RemoteHost(conn)`), on channels 1, 2 and 3, its `PtyHost`
//! over `Open{Pty}` channels, so a remote window's terminals and tasks run
//! on the host, and its `ProcessHost` over `Open{Process}` channels and
//! channel 5, so its runs, tests, formatters and kernels do too. It is
//! fe-collab's `RoomHost` too, on channel 6: pairing sessions on the host.
//!
//! Each call blocks, as the traits' do, so callers run it off the UI
//! thread (D § 11: nothing on it awaits the network). A call is one
//! request. When its link drops, a read waits for the next connection
//! ([`Conn::reconnected`]) and runs once more on it; a write fails with
//! [`LinkError::Lost`], as its outcome isn't known (D § 7). A watch
//! watches again on each next connection, and a search or file list that
//! has delivered nothing yet runs again once. A pairing session joins
//! again on each next connection. Dropping a watch's or a pairing
//! session's subscription, or a search's stream, cancels its request. A
//! program, like a shell, isn't started again on a lost link, and belongs
//! to the session that started it; a pty's channel and a program's resume
//! on the next connection of that session, which the reconnect's
//! `Hello.resume` asks for ([`RemoteHost::resume_streams`]).
//!
//! [`Forwards`] are the window's forwarded ports over the same [`Conn`]
//! (D § 8): a loopback listener each, relayed over `Open{Tcp}` channels.
//! [`RemoteHost::listening_ports`] follows the ports the session's programs
//! listen on, on channel 7, for the window to offer to forward.
//! An [`OpenRequest`] is the host's, to open files here (D § 6).

mod collab;
mod conn;
mod follow;
mod forward;
mod fs;
mod open;
mod ports;
mod process;
mod pty;
mod relay;
mod search;
mod watch;
mod wire;

pub use conn::{Conn, LinkError};
pub(crate) use forward::open_tcp;
pub use forward::{BadPortSpec, Forward, ForwardSource, Forwards, PortSpec, Unbound};
pub use open::{OpenFile, OpenRequest, Refusal};
pub(crate) use relay::{Channel, ChildIn, ChildOut};

use conn::Attempt;
use fe_host::HostSet;
use fe_remote_proto::{
    Mux, ResumableStream, ResumeHandle, SessionToken, StreamEvent, StreamOffset,
};
use std::ffi::OsString;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

/// A host reached over a connection to its tenmoku-server. Cheap to
/// clone: every clone calls over the same [`Conn`].
#[derive(Clone, Debug)]
pub struct RemoteHost {
    conn: Conn,
    /// The host's login-shell `PATH`, once it has said.
    login_path: Arc<OnceLock<Option<OsString>>>,
}

impl RemoteHost {
    pub fn new(conn: Conn) -> RemoteHost {
        RemoteHost {
            conn,
            login_path: Arc::default(),
        }
    }

    pub fn conn(&self) -> &Conn {
        &self.conn
    }

    /// The `Hello.resume` streams for a reconnect of this host's session:
    /// each of its ptys' and programs' channels, and where this side has
    /// read to. Ask right before each attempt to connect; they then take
    /// themselves up on the connection [`Conn::reconnected`] puts in. One
    /// left out of the list is let go by the host: a pty is hung up, and a
    /// program's pipes close.
    pub fn resume_streams(&self) -> Vec<StreamOffset> {
        let Some(connection) = self.conn.current() else {
            return Vec::new();
        };
        let session = connection.welcome().session;
        (kept().iter())
            .filter(|kept| kept.session == session)
            .map(|kept| kept.handle.offset())
            .collect()
    }

    /// A remote window's hosts: this one for each trait.
    pub fn host_set(&self) -> HostSet {
        HostSet {
            fs: Arc::new(self.clone()),
            watch: Arc::new(self.clone()),
            search: Arc::new(self.clone()),
            process: Arc::new(self.clone()),
            pty: Arc::new(self.clone()),
        }
    }
}

/// The channels a reconnect may resume, ptys' and programs', by their
/// session. Kept for the process, not in a [`RemoteHost`]: a window makes a
/// new one on each reconnect.
static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

struct Kept {
    id: u64,
    session: SessionToken,
    handle: ResumeHandle,
}

fn kept() -> MutexGuard<'static, Vec<Kept>> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// A channel's entry in [`KEPT`], there while this is.
struct Listed(u64);

impl Listed {
    /// Lists the channel just opened on `attempt`'s link, unless that link
    /// is lost. A redial asks for the list only once the link is lost, and
    /// both look under the list's lock: so a channel listed here is on every
    /// redial's list, and one a redial may have left out, for the host to
    /// let go, fails its open instead.
    fn new(attempt: &Attempt, handle: ResumeHandle) -> io::Result<Listed> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut kept = kept();
        if attempt.mux().lost().is_some() {
            return Err(attempt.lost());
        }
        kept.push(Kept {
            id,
            session: attempt.connection.welcome().session,
            handle,
        });
        Ok(Listed(id))
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        kept().retain(|kept| kept.id != self.0);
    }
}

/// The first event of a channel just made. A lost link doesn't end a
/// resumable stream, and one that hasn't said how it began fails its open
/// with it: `None` then, as at the stream's end.
fn first_event(mux: &Mux, stream: &mut ResumableStream) -> Option<StreamEvent> {
    let wake = Arc::new(Wakeup::default());
    let waker = Waker::from(wake.clone());
    let mut cx = Context::from_waker(&waker);
    loop {
        match stream.poll_recv(&mut cx) {
            Poll::Ready(event) => return event,
            Poll::Pending if mux.poll_lost(&mut cx).is_ready() => return None,
            Poll::Pending => wake.wait(None),
        }
    }
}

/// What a thread polling a reply waits on: the reply's waker, and a stop
/// from whoever dropped what it feeds.
#[derive(Default)]
struct Wakeup {
    woken: Mutex<bool>,
    changed: Condvar,
    stopped: AtomicBool,
}

impl Wakeup {
    /// Waits for a wake since the last, at most `timeout` if given.
    fn wait(&self, timeout: Option<Duration>) {
        let mut woken = self.woken.lock().unwrap_or_else(|e| e.into_inner());
        if !*woken {
            woken = match timeout {
                Some(timeout) => {
                    (self.changed.wait_timeout(woken, timeout))
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => (self.changed.wait(woken)).unwrap_or_else(|e| e.into_inner()),
            };
        }
        *woken = false;
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.wake_up();
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    fn wake_up(&self) {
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

/// A session of this machine served in this process, for the tests of
/// what calls over it.
#[cfg(test)]
pub(crate) fn served() -> crate::Connection {
    use fe_remote_proto::{Config, Location, Mux, PathBytes};
    let (client, server) = std::os::unix::net::UnixStream::pair().unwrap();
    let server = tenmoku_server::socket_link(server).unwrap();
    std::thread::spawn(move || tenmoku_server::serve(server, tenmoku_server::Config::default()));
    let config = Config {
        heartbeat: None,
        ..Config::default()
    };
    let location = Location {
        destination: "test".into(),
        path: PathBytes(b"/".to_vec()),
    };
    let link = tenmoku_server::socket_link(client).unwrap();
    let (mux, welcome) = Mux::client(link, config, location, None).unwrap();
    crate::Connection::over(mux, welcome)
}
