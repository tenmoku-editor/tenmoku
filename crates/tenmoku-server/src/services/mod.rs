//! The services on the fixed channels (D § 2.2): 1 fs, 2 watch, 3
//! search and 6 collab. The server is the host side of fe-host's `FsHost`,
//! `WatchHost` and `SearchHost` (D § 5): each request is one call of the
//! session's [`Hosts`], fe-project's local impls unless a test gives its
//! own, and its reply is what that call returned. Channel 5, process
//! control, is [`crate::process`]'s, over the [`Hosts`]' `ProcessHost`.
//! Channel 6 is the host side of fe-collab's `RoomHost`, the daemon's one
//! set of rooms.
//!
//! A session's resumable watches outlive its links, in its [`Watches`].
//!
//! An fs request runs on one of the session's few fs workers, but for one
//! that uploads its bytes, which takes them on a thread of its own. A watch or a
//! search runs on a thread of its own for as long as it streams, and stops
//! when the client cancels it or the link goes, as does a collab join.

mod collab;
mod fs;
mod pool;
mod pump;
mod search;
mod watch;

pub(crate) use watch::Watches;

use fe_collab::RoomHost;
use fe_host::LoginShell;
use fe_host::{FsHost, LocalProcess, ProcessHost, SearchHost, WatchHost};
use fe_lsp::LoginPath;
use fe_remote_proto::{
    CHUNK, Event, Incoming, IoError, IoKind, MuxError, Status, Stream, encoded_len,
};
use pool::Pool;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The fs workers a session may run at once. A write or a create, which
/// uploads, runs on a thread of its own instead.
pub const FS_WORKERS: usize = 8;

/// The host impls a session's requests call.
#[derive(Clone)]
pub struct Hosts {
    pub fs: Arc<dyn FsHost>,
    pub watch: Arc<dyn WatchHost>,
    pub search: Arc<dyn SearchHost>,
    /// What `Open{Process}` starts programs with, and channel 5's `which`
    /// and `login_path` ask.
    pub process: Arc<dyn ProcessHost>,
}

impl Hosts {
    /// This machine's: fe-project's `LocalTreeFs`, `LocalWatch` and
    /// `LocalSearch`, as a local window has them, and fe-host's
    /// `LocalProcess` looking programs up on the login shell's `PATH`
    /// ([`HostShell::system`]).
    pub fn local() -> Hosts {
        Hosts {
            fs: Arc::new(fe_project::LocalTreeFs::new()),
            watch: Arc::new(fe_project::LocalWatch),
            search: Arc::new(fe_project::LocalSearch),
            process: Arc::new(LocalProcess::with_login_shell(
                Arc::new(HostShell::system()),
            )),
        }
    }
}

/// The host user's login shell, as fe-lsp's [`LoginPath`] finds its `PATH`
/// (D § 3): what `LocalProcess` looks bare programs up on, here as in a
/// local window (fe-workbench's `SystemLoginShell`).
pub struct HostShell(Option<Arc<LoginPath>>);

impl HostShell {
    /// `$SHELL`'s, as [`LoginPath::system`] has it: run once per daemon.
    pub fn system() -> HostShell {
        HostShell(None)
    }

    /// The login shell `shell`'s.
    pub fn new(shell: impl Into<PathBuf>) -> HostShell {
        HostShell(Some(Arc::new(LoginPath::new(shell))))
    }

    /// A login shell already run: one whose `PATH` a test has checked it
    /// gave, so load can't have starved it past fe-lsp's limit.
    pub fn from_login(login: Arc<LoginPath>) -> HostShell {
        HostShell(Some(login))
    }

    fn login(&self) -> &LoginPath {
        self.0.as_deref().unwrap_or_else(|| LoginPath::system())
    }
}

impl LoginShell for HostShell {
    fn path(&self) -> Option<OsString> {
        self.login().path().map(OsStr::to_owned)
    }

    fn which(&self, program: &OsStr) -> Option<PathBuf> {
        // A bare name is looked up on a `PATH`, whatever the folder.
        self.login()
            .resolve(Path::new(program), None, Path::new(""))
    }
}

/// One session's services, for as long as its link serves it.
pub(crate) struct Services {
    hosts: Hosts,
    /// The session's, which outlive this link.
    watches: Arc<Watches>,
    /// This link's number among the session's ([`Watches::relink`]).
    link: u64,
    fs_workers: Pool,
    collab: collab::Service,
}

impl Services {
    pub(crate) fn new(
        hosts: Hosts,
        watches: Arc<Watches>,
        link: u64,
        rooms: Arc<dyn RoomHost>,
    ) -> Services {
        Services {
            hosts,
            watches,
            link,
            fs_workers: Pool::new("fs-service", FS_WORKERS),
            collab: collab::Service::new(rooms),
        }
    }

    /// Starts serving a request on a fixed service channel.
    pub(crate) fn serve(&self, incoming: Incoming) {
        use fe_remote_proto::chan;
        match incoming.header.chan {
            chan::FS if fs::uploads(&incoming) => {
                let host = self.hosts.fs.clone();
                on_a_thread("fs-upload", incoming, move |incoming| {
                    fs::serve(&*host, incoming);
                });
            }
            chan::FS => {
                let host = self.hosts.fs.clone();
                let job = Box::new(move || fs::serve(&*host, incoming));
                if let Err(job) = self.fs_workers.run(job) {
                    // No worker could start: answer here rather than not at
                    // all, holding up the requests behind it.
                    job();
                }
            }
            chan::WATCH => {
                let host = self.hosts.watch.clone();
                let watches = self.watches.clone();
                let link = self.link;
                on_a_thread("watch-service", incoming, move |incoming| {
                    watch::serve(&*host, &watches, link, incoming);
                });
            }
            chan::SEARCH => {
                let host = self.hosts.search.clone();
                on_a_thread("search-service", incoming, move |incoming| {
                    search::serve(&*host, incoming);
                });
            }
            chan::COLLAB => self.collab.serve(incoming),
            c => {
                let _ = incoming.stream.end(Status::Error(IoError {
                    kind: IoKind::Unsupported,
                    message: format!("this tenmoku-server has no service on channel {c}"),
                }));
            }
        }
    }
}

/// Runs `serve` on a thread named `name`, or ends the request with why
/// there is none.
pub(crate) fn on_a_thread(
    name: &str,
    incoming: Incoming,
    serve: impl FnOnce(Incoming) + Send + 'static,
) {
    // The request comes back if the thread doesn't start.
    let slot = Arc::new(Mutex::new(Some(incoming)));
    let taken = slot.clone();
    let started = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let incoming = taken.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(incoming) = incoming {
                serve(incoming);
            }
        });
    if let Err(e) = started {
        log!("can't start a {name} thread: {e}");
        let incoming = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(incoming) = incoming {
            let _ = incoming.stream.end(io_failure(&e));
        }
    }
}

/// How many bytes of an upload are set aside before they arrive: past
/// this, the buffer grows as they come, so a `len` alone can't make the
/// server allocate.
const UPLOAD_RESERVE: u64 = 16 << 20;

/// Why a request ended early.
pub(crate) enum Failed {
    /// The host's call failed, or the request was malformed.
    Io(io::Error),
    /// The reply couldn't go on: the client cancelled, or the link went.
    Mux(MuxError),
}

impl From<io::Error> for Failed {
    fn from(e: io::Error) -> Failed {
        Failed::Io(e)
    }
}

impl From<MuxError> for Failed {
    fn from(e: MuxError) -> Failed {
        Failed::Mux(e)
    }
}

/// The `len` bytes a request uploads after it, as `Data` bodies of type `B`
/// on its stream, each of which `bytes_of` takes a chunk from: `None` for a
/// body that isn't one. A cancel, or the link's loss, before the last of
/// them is in, ends it with [`MuxError::Cancelled`].
pub(crate) fn upload<B: DeserializeOwned>(
    stream: &mut Stream,
    len: u64,
    bytes_of: impl Fn(B) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, Failed> {
    let reserve = usize::try_from(len.min(UPLOAD_RESERVE)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(reserve);
    while (bytes.len() as u64) < len {
        let data = match stream.recv() {
            Some(Event::Data(data)) => data,
            // A reply's inbox closes on a cancel or a lost link; the peer
            // never ends its own request.
            Some(Event::End(_)) | None => return Err(Failed::Mux(MuxError::Cancelled)),
        };
        let chunk = match stream.decode::<B>(&data).map(&bytes_of) {
            Ok(Some(chunk)) => chunk,
            Ok(None) => {
                return Err(invalid("an upload sent something other than bytes".into()).into());
            }
            Err(e) => return Err(invalid(e.to_string()).into()),
        };
        if bytes.len() as u64 + chunk.len() as u64 > len {
            return Err(invalid(format!("an upload sent more than its {len} bytes")).into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Ends `stream` as `result` says: `Cancelled` when the client cancelled,
/// even if the work it asked for got done, and not at all once the link is
/// gone, for no one is there to answer.
pub(crate) fn end_with(stream: &Stream, result: Result<(), Failed>) {
    let status = match result {
        // A cancel that lands while the host's call runs doesn't undo it,
        // but the request still ends as the client asked.
        Ok(()) if stream.cancelled() => Status::Cancelled,
        Ok(()) => Status::Ok,
        Err(Failed::Io(e)) => io_failure(&e),
        Err(Failed::Mux(MuxError::Cancelled)) => Status::Cancelled,
        Err(Failed::Mux(MuxError::LinkLost(_))) => return,
        Err(Failed::Mux(e)) => pump::mux_failure(&e),
    };
    let _ = stream.end(status);
}

/// Refuses to call the host for a request the client has cancelled: one
/// that waited for a worker or its turn, or whose upload just ended.
pub(crate) fn go_on(stream: &Stream) -> Result<(), Failed> {
    if stream.cancelled() {
        return Err(Failed::Mux(MuxError::Cancelled));
    }
    Ok(())
}

pub(crate) fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A host's error as the reply's status.
pub(crate) fn io_failure(e: &io::Error) -> Status {
    Status::Error(IoError::from(e))
}

/// `path` on this host, which must be absolute: a host path (D § 6), never
/// one the daemon's working directory would resolve.
pub(crate) fn absolute(path: &fe_remote_proto::PathBytes) -> io::Result<PathBuf> {
    let path = crate::convert::path(path);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(not_absolute(&path))
    }
}

fn not_absolute(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} isn't an absolute path on this host", path.display()),
    )
}

/// Sends `items` as the bodies `wrap` makes of them: as many to a frame as
/// keep its body under [`CHUNK`], and at most `most`. An item over that on
/// its own goes alone.
pub(crate) fn send_batched<X: Serialize, B: Serialize>(
    stream: &Stream,
    items: impl IntoIterator<Item = X>,
    most: usize,
    wrap: impl Fn(Vec<X>) -> B,
) -> Result<(), MuxError> {
    let base = encoded_len(&wrap(Vec::new()))?;
    batched(items, base, most, |batch| stream.send(&wrap(batch)))
}

/// Hands `items` to `each` in batches, each as many as keep a body of
/// `base` bytes with none of them, plus theirs, under [`CHUNK`], and at
/// most `most`. An item over that on its own goes alone.
pub(crate) fn batched<X: Serialize>(
    items: impl IntoIterator<Item = X>,
    base: usize,
    most: usize,
    mut each: impl FnMut(Vec<X>) -> Result<(), MuxError>,
) -> Result<(), MuxError> {
    // Room for the batch's length to grow.
    let base = base + 4;
    let mut batch = Vec::new();
    let mut size = base;
    for item in items {
        let len = encoded_len(&item)?;
        if !batch.is_empty() && (size + len > CHUNK || batch.len() == most) {
            each(std::mem::take(&mut batch))?;
            size = base;
        }
        size += len;
        batch.push(item);
    }
    if !batch.is_empty() {
        each(batch)?;
    }
    Ok(())
}
