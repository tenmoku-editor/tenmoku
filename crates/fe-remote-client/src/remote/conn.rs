//! [`Conn`]: the connection a window's [`super::RemoteHost`] works over
//! (D § 5's `RemoteHost(conn)`), and the next one once the link drops
//! (D § 7, "On resume").

use crate::Connection;
use fe_remote_proto::{Lost, Mux, SessionToken};
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// How often work that waits on the link looks whether it is still
/// wanted, where nothing tells it: a search whose stream was dropped.
pub(crate) const STOP_POLL: Duration = Duration::from_millis(20);

/// The connection a window's remote hosts call over: the one connected
/// now, replaced by whoever reconnects the window when its link drops. A
/// read that lost its link waits for the next connection and runs once
/// more on it; a write never does (D § 7). Cheap to clone: every clone is
/// the same connection.
#[derive(Clone)]
pub struct Conn(Arc<Slot>);

struct Slot {
    state: Mutex<Current>,
    changed: Condvar,
    /// Told after each [`Conn::reconnected`] and [`Conn::disconnected`],
    /// with no lock held: a window's port forwards.
    watchers: Mutex<Vec<Weak<Watcher>>>,
}

/// What [`Conn::watch`] calls.
pub(crate) type Watcher = dyn Fn() + Send + Sync;

struct Current {
    connection: Option<Arc<Connection>>,
    /// Counts the connections put in, so a call knows whether the one it
    /// lost has been replaced.
    generation: u64,
    /// The last connection's session, kept past a disconnect.
    session: SessionToken,
    /// Counts the connections put in with a session other than the one
    /// before's.
    sessions: u64,
    /// No next connection is coming.
    disconnected: bool,
    /// Counts the disconnects, so a watcher told late still sees one that
    /// a reconnect has followed.
    disconnects: u64,
}

/// Where a [`Conn`] is: which connection, and how many disconnects it has
/// been through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Epoch {
    pub(crate) generation: u64,
    pub(crate) disconnects: u64,
    pub(crate) disconnected: bool,
    /// [`Conn::fresh_sessions`], so a watcher told late still sees a fresh
    /// session that a resume has followed.
    pub(crate) sessions: u64,
}

/// Why a remote call failed for the link rather than for the host: the
/// inner error of the [`io::Error`] it fails with, for the caller to word
/// ([`LinkError::of`]), such as a tab's "Not loaded — reconnecting" or a
/// save's *save pending* (D § 11).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    /// The link dropped while the call was in flight, or before it went:
    /// a write, whose outcome isn't known (it may have been committed), or
    /// a read whose one retry lost its link too. `ConnectionAborted`.
    #[error("the connection to the host was lost: {0}")]
    Lost(Lost),
    /// No next connection is coming: the window is disconnected.
    /// `NotConnected`.
    #[error("not connected to the host")]
    Disconnected,
}

impl LinkError {
    /// The [`LinkError`] `error` carries, if it does.
    pub fn of(error: &io::Error) -> Option<&LinkError> {
        error.get_ref()?.downcast_ref()
    }
}

impl From<LinkError> for io::Error {
    fn from(error: LinkError) -> io::Error {
        let kind = match error {
            LinkError::Lost(_) => io::ErrorKind::ConnectionAborted,
            LinkError::Disconnected => io::ErrorKind::NotConnected,
        };
        io::Error::new(kind, error)
    }
}

/// Whether a call may run again on the next connection once its link is
/// lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Retry {
    /// A read: running it twice changes nothing on the host.
    Once,
    /// A write, or anything else that changes the host: its first run may
    /// have done it.
    Never,
}

/// How one run of a call went.
pub(crate) enum Failed {
    /// The host answered with an error, or the reply made no sense.
    Io(io::Error),
    /// The link went before the reply's end.
    Lost,
}

impl From<io::Error> for Failed {
    fn from(error: io::Error) -> Failed {
        Failed::Io(error)
    }
}

/// One connection a call runs on: which it is, and the connection.
pub(crate) struct Attempt {
    pub(crate) generation: u64,
    pub(crate) connection: Arc<Connection>,
}

impl Attempt {
    pub(crate) fn mux(&self) -> &Mux {
        self.connection.mux()
    }

    /// The error for a call that lost this attempt's link.
    pub(crate) fn lost(&self) -> io::Error {
        LinkError::Lost(self.mux().lost().unwrap_or(Lost::Eof)).into()
    }
}

impl Conn {
    pub fn new(connection: Connection) -> Conn {
        let session = connection.welcome().session;
        Conn(Arc::new(Slot {
            state: Mutex::new(Current {
                session,
                sessions: 0,
                connection: Some(Arc::new(connection)),
                generation: 0,
                disconnected: false,
                disconnects: 0,
            }),
            changed: Condvar::new(),
            watchers: Mutex::new(Vec::new()),
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Current> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The connection calls go over now; `None` once disconnected.
    pub fn current(&self) -> Option<Arc<Connection>> {
        self.lock().connection.clone()
    }

    /// The link is back: `connection` replaces the one that was lost, and
    /// the reads waiting for it run again on it. Says whether it resumed
    /// the session of the connection before it: if not, the session is
    /// fresh, and what the old one held on the host (ptys, streams,
    /// watches) is gone.
    pub fn reconnected(&self, connection: Connection) -> bool {
        let session = connection.welcome().session;
        let mut st = self.lock();
        let resumed = st.session == session;
        if !resumed {
            st.session = session;
            st.sessions += 1;
        }
        st.connection = Some(Arc::new(connection));
        st.generation += 1;
        st.disconnected = false;
        self.0.changed.notify_all();
        drop(st);
        self.tell_watchers();
        resumed
    }

    /// How many times [`Conn::reconnected`] has put in a fresh session. A
    /// stream's owner that notes it when the stream is made knows, while it's
    /// unchanged, that the session the stream is on is still the one.
    pub fn fresh_sessions(&self) -> u64 {
        self.epoch().sessions
    }

    /// Hangs up the connection now, if any, even while a watch, a forward
    /// or a call in flight holds it: they end with [`LinkError`]. Run it
    /// before [`Conn::disconnected`] where a link is ended on purpose.
    pub fn shutdown(&self) {
        if let Some(connection) = self.current() {
            connection.shutdown();
        }
    }

    /// No next connection is coming (the grace ended, say, or the window
    /// closed): the reads waiting for one fail with
    /// [`LinkError::Disconnected`], as does every call until
    /// [`Conn::reconnected`].
    pub fn disconnected(&self) {
        let mut st = self.lock();
        st.connection = None;
        st.disconnected = true;
        st.disconnects += 1;
        self.0.changed.notify_all();
        drop(st);
        self.tell_watchers();
    }

    /// The connection's generation, the disconnects so far, and whether
    /// it's disconnected now, read together.
    pub(crate) fn epoch(&self) -> Epoch {
        let st = self.lock();
        Epoch {
            generation: st.generation,
            disconnects: st.disconnects,
            disconnected: st.disconnected,
            sessions: st.sessions,
        }
    }

    /// Calls `watcher` after each [`Conn::reconnected`] and
    /// [`Conn::disconnected`], until it's dropped. It's called with no lock
    /// held, and may be called for two changes at once, or late: it should
    /// read the [`Conn::epoch`], not count calls.
    pub(crate) fn watch(&self, watcher: &Arc<Watcher>) {
        let mut watchers = self.0.watchers.lock().unwrap_or_else(|e| e.into_inner());
        watchers.retain(|w| w.strong_count() > 0);
        watchers.push(Arc::downgrade(watcher));
    }

    fn tell_watchers(&self) {
        let watchers: Vec<Arc<Watcher>> = {
            let mut watchers = self.0.watchers.lock().unwrap_or_else(|e| e.into_inner());
            watchers.retain(|w| w.strong_count() > 0);
            watchers.iter().filter_map(Weak::upgrade).collect()
        };
        for watcher in watchers {
            watcher();
        }
    }

    /// The connection now.
    pub(crate) fn live(&self) -> io::Result<Attempt> {
        let st = self.lock();
        match &st.connection {
            Some(connection) => Ok(Attempt {
                generation: st.generation,
                connection: connection.clone(),
            }),
            None => Err(LinkError::Disconnected.into()),
        }
    }

    /// The connection after `attempt`'s, waiting for one if need be.
    pub(crate) fn next(&self, attempt: &Attempt) -> io::Result<Attempt> {
        let mut st = self.lock();
        loop {
            if let Some(next) = Self::after(&st, attempt)? {
                return Ok(next);
            }
            st = (self.0.changed.wait(st)).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// [`Conn::next`], or `None` once `stopped` says so: it's asked every
    /// [`STOP_POLL`] while this waits.
    pub(crate) fn next_unless(
        &self,
        attempt: &Attempt,
        stopped: impl Fn() -> bool,
    ) -> io::Result<Option<Attempt>> {
        let mut st = self.lock();
        loop {
            if let Some(next) = Self::after(&st, attempt)? {
                return Ok(Some(next));
            }
            if stopped() {
                return Ok(None);
            }
            st = (self.0.changed.wait_timeout(st, STOP_POLL))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn after(st: &Current, attempt: &Attempt) -> io::Result<Option<Attempt>> {
        if st.disconnected {
            return Err(LinkError::Disconnected.into());
        }
        Ok(match &st.connection {
            Some(connection) if st.generation != attempt.generation => Some(Attempt {
                generation: st.generation,
                connection: connection.clone(),
            }),
            _ => None,
        })
    }

    /// Runs `call` on the connection, and, for [`Retry::Once`], once more
    /// on the next connection should the first lose its link. A call that
    /// loses its link and isn't run again fails with [`LinkError::Lost`].
    pub(crate) fn run<T>(
        &self,
        retry: Retry,
        mut call: impl FnMut(&Mux) -> Result<T, Failed>,
    ) -> io::Result<T> {
        self.run_on(retry, |attempt| call(attempt.mux()))
            .map(|(value, _)| value)
    }

    /// [`Conn::run`], saying which connection the call ended on.
    pub(crate) fn run_on<T>(
        &self,
        retry: Retry,
        mut call: impl FnMut(&Attempt) -> Result<T, Failed>,
    ) -> io::Result<(T, Attempt)> {
        let mut attempt = self.live()?;
        let mut retried = false;
        loop {
            match call(&attempt) {
                Ok(value) => return Ok((value, attempt)),
                Err(Failed::Io(error)) => return Err(error),
                Err(Failed::Lost) if retry == Retry::Never || retried => {
                    return Err(attempt.lost());
                }
                Err(Failed::Lost) => {
                    attempt = self.next(&attempt)?;
                    retried = true;
                }
            }
        }
    }
}

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Conn").finish_non_exhaustive()
    }
}
